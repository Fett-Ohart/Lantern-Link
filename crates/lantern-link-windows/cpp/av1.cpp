// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// Packing AV1 on the graphics card, through the encoder its driver gives
// Windows (Media Foundation's "hardware" encoders: NVIDIA RTX 40 and newer,
// AMD RX 7000 and newer, Intel Arc and newer). Written from Microsoft's
// public documentation. src/av1_win.rs uses it, behind the check that every
// card has to pass first (lantern_video::card).
//
// Such encoders work by events: they say when they want a picture and when
// they have a packed one. Here each picture is waited for, so one goes in
// and the same one comes out.

#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <d3d11.h>
#include <dxgi.h>
#include <initguid.h>
#include <codecapi.h>
#include <mfapi.h>
#include <mferror.h>
#include <mfidl.h>
#include <mftransform.h>
#include <strmif.h>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <new>

namespace {

template <class T> void drop(T *&p) {
    if (p) p->Release();
    p = nullptr;
}

template <class F> F find(const wchar_t *dll, const char *name) {
    HMODULE m = LoadLibraryExW(dll, nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    return m ? reinterpret_cast<F>(reinterpret_cast<void *>(GetProcAddress(m, name))) : nullptr;
}

template <class T, class U> bool as(U *from, REFIID iid, T **to) {
    return from && SUCCEEDED(from->QueryInterface(iid, reinterpret_cast<void **>(to))) && *to;
}

struct System {
    decltype(&MFTEnumEx) list;
    decltype(&MFCreateMediaType) media_type;
    decltype(&MFCreateMemoryBuffer) buffer;
    decltype(&MFCreateSample) sample;
    HRESULT(WINAPI *manager)(UINT *, IMFDXGIDeviceManager **);
    decltype(&D3D11CreateDevice) device;
    HRESULT(WINAPI *factory)(REFIID, void **);
};

System look_up() {
    System s;
    s.list = find<decltype(s.list)>(L"mfplat.dll", "MFTEnumEx");
    s.media_type = find<decltype(s.media_type)>(L"mfplat.dll", "MFCreateMediaType");
    s.buffer = find<decltype(s.buffer)>(L"mfplat.dll", "MFCreateMemoryBuffer");
    s.sample = find<decltype(s.sample)>(L"mfplat.dll", "MFCreateSample");
    s.manager = find<decltype(s.manager)>(L"mfplat.dll", "MFCreateDXGIDeviceManager");
    s.device = find<decltype(s.device)>(L"d3d11.dll", "D3D11CreateDevice");
    s.factory = find<decltype(s.factory)>(L"dxgi.dll", "CreateDXGIFactory1");
    return s;
}

// Counts what the encoder says. It lives as long as anyone holds it, so an
// event that comes while the encoder is being closed finds it still there.
class Ears final : public IMFAsyncCallback {
public:
    Ears(IMFMediaEventGenerator *from) : from_(from), bell(CreateEventW(nullptr, FALSE, FALSE, nullptr)) { from_->AddRef(); }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
        if (iid == IID_IUnknown || iid == IID_IMFAsyncCallback) {
            *out = static_cast<IMFAsyncCallback *>(this);
            AddRef();
            return S_OK;
        }
        *out = nullptr;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return InterlockedIncrement(&refs_); }
    ULONG STDMETHODCALLTYPE Release() override {
        const LONG n = InterlockedDecrement(&refs_);
        if (n == 0) {
            from_->Release();
            if (bell) CloseHandle(bell);
            this->~Ears();
            std::free(this);
        }
        return n;
    }
    HRESULT STDMETHODCALLTYPE GetParameters(DWORD *, DWORD *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE Invoke(IMFAsyncResult *r) override {
        IMFMediaEvent *e = nullptr;
        if (SUCCEEDED(from_->EndGetEvent(r, &e)) && e) {
            MediaEventType t = MEUnknown;
            HRESULT status = S_OK;
            e->GetType(&t);
            e->GetStatus(&status);
            e->Release();
            if (t == METransformNeedInput) InterlockedIncrement(&wants);
            if (t == METransformHaveOutput) InterlockedIncrement(&has);
            if (t == MEError || FAILED(status)) InterlockedExchange(&dead, 1);
            listen();
        } else {
            InterlockedExchange(&dead, 1);
        }
        if (bell) SetEvent(bell);
        return S_OK;
    }
    void listen() {
        if (closing || FAILED(from_->BeginGetEvent(this, nullptr))) InterlockedExchange(&dead, 1);
    }
    // Wait until `what` is above 0 and take one.
    bool take(volatile LONG &what, DWORD ms) {
        const ULONGLONG until = GetTickCount64() + ms;
        for (;;) {
            if (InterlockedDecrement(&what) >= 0) return true;
            InterlockedIncrement(&what);
            const ULONGLONG now = GetTickCount64();
            if (dead || !bell || now >= until) return false;
            WaitForSingleObject(bell, static_cast<DWORD>(until - now));
        }
    }

private:
    ~Ears() = default;
    IMFMediaEventGenerator *from_;
    volatile LONG refs_ = 1;

public:
    HANDLE bell;
    volatile LONG wants = 0, has = 0, dead = 0, closing = 0;
};

Ears *new_ears(IMFMediaEventGenerator *g) {
    void *p = std::malloc(sizeof(Ears));
    return p ? ::new (p) Ears(g) : nullptr;
}

struct Packer {
    System sys;
    IMFTransform *mft;
    IMFActivate *made_by;
    ICodecAPI *knobs;
    IMFDXGIDeviceManager *manager;
    Ears *ears;
    DWORD in_id, out_id;
    UINT32 w, h, fps;
    LONGLONG at;
    bool fresh;
    BYTE *out;
    size_t out_room, out_len;
    BYTE head[1024];
    UINT32 head_len;
};

// 100-nanosecond steps, as Media Foundation counts time.
constexpr LONGLONG kSecond = 10000000;

void free_packer(Packer *p) {
    if (!p) return;
    if (p->ears) InterlockedExchange(&p->ears->closing, 1);
    if (p->mft) {
        p->mft->ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        p->mft->ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
        if (p->manager) p->mft->ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0);
        IMFShutdown *s = nullptr;
        if (as(p->mft, IID_IMFShutdown, &s)) {
            s->Shutdown();
            s->Release();
        }
    }
    drop(p->knobs);
    drop(p->mft);
    if (p->made_by) p->made_by->ShutdownObject();
    drop(p->made_by);
    drop(p->ears);
    drop(p->manager);
    std::free(p->out);
    std::free(p);
}

bool knob(Packer *p, const GUID &which, ULONG value) {
    if (!p->knobs) return false;
    VARIANT v;
    std::memset(&v, 0, sizeof v);
    v.vt = VT_UI4;
    v.ulVal = value;
    return SUCCEEDED(p->knobs->SetValue(&which, &v));
}

bool knob_on(Packer *p, const GUID &which, bool on) {
    if (!p->knobs) return false;
    VARIANT v;
    std::memset(&v, 0, sizeof v);
    v.vt = VT_BOOL;
    v.boolVal = on ? VARIANT_TRUE : VARIANT_FALSE;
    return SUCCEEDED(p->knobs->SetValue(&which, &v));
}

UINT64 pair(UINT32 a, UINT32 b) { return static_cast<UINT64>(a) << 32 | b; }

HRESULT shape(IMFMediaType *t, const Packer *p, const GUID &format) {
    HRESULT hr = t->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video);
    if (SUCCEEDED(hr)) hr = t->SetGUID(MF_MT_SUBTYPE, format);
    if (SUCCEEDED(hr)) hr = t->SetUINT64(MF_MT_FRAME_SIZE, pair(p->w, p->h));
    if (SUCCEEDED(hr)) hr = t->SetUINT64(MF_MT_FRAME_RATE, pair(p->fps, 1));
    if (SUCCEEDED(hr)) hr = t->SetUINT64(MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1));
    if (SUCCEEDED(hr)) hr = t->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive);
    if (SUCCEEDED(hr)) hr = t->SetUINT32(MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709);
    if (SUCCEEDED(hr)) hr = t->SetUINT32(MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235);
    return hr;
}

// The sequence header, for encoders that keep it apart from the pictures.
void read_head(Packer *p) {
    IMFMediaType *t = nullptr;
    p->head_len = 0;
    if (FAILED(p->mft->GetOutputCurrentType(p->out_id, &t)) || !t) return;
    UINT32 n = 0;
    if (SUCCEEDED(t->GetBlob(MF_MT_MPEG_SEQUENCE_HEADER, p->head, sizeof p->head, &n)) && n <= sizeof p->head) p->head_len = n;
    t->Release();
}

HRESULT set_out(Packer *p, UINT32 bps) {
    IMFMediaType *t = nullptr;
    HRESULT hr = p->sys.media_type(&t);
    if (SUCCEEDED(hr)) hr = shape(t, p, MFVideoFormat_AV1);
    if (SUCCEEDED(hr)) hr = t->SetUINT32(MF_MT_AVG_BITRATE, bps);
    // Main profile: 8 bits, color at half size.
    if (SUCCEEDED(hr)) hr = t->SetUINT32(MF_MT_MPEG2_PROFILE, 1);
    if (SUCCEEDED(hr)) hr = p->mft->SetOutputType(p->out_id, t, 0);
    drop(t);
    return hr;
}

HRESULT set_in(Packer *p) {
    IMFMediaType *t = nullptr;
    HRESULT hr = p->sys.media_type(&t);
    if (SUCCEEDED(hr)) hr = shape(t, p, MFVideoFormat_NV12);
    if (SUCCEEDED(hr)) hr = p->mft->SetInputType(p->in_id, t, 0);
    drop(t);
    if (SUCCEEDED(hr)) return hr;
    // Its own idea of the same thing.
    for (DWORD i = 0; i < 32; i++) {
        GUID format = {};
        if (FAILED(p->mft->GetInputAvailableType(p->in_id, i, &t))) break;
        const bool fits = SUCCEEDED(t->GetGUID(MF_MT_SUBTYPE, &format)) && format == MFVideoFormat_NV12;
        if (fits) hr = p->mft->SetInputType(p->in_id, t, 0);
        drop(t);
        if (fits && SUCCEEDED(hr)) return hr;
    }
    return hr;
}

// A device on the graphics card whose maker the encoder names ("VEN_10DE").
IMFDXGIDeviceManager *manager_for(const System &sys, IMFActivate *made_by) {
    if (!sys.manager || !sys.device || !sys.factory) return nullptr;
    WCHAR maker[64] = L"";
    UINT32 n = 0;
    unsigned vendor = 0;
    if (made_by && SUCCEEDED(made_by->GetString(MFT_ENUM_HARDWARE_VENDOR_ID_Attribute, maker, 64, &n)) && wcsncmp(maker, L"VEN_", 4) == 0) {
        vendor = static_cast<unsigned>(wcstoul(maker + 4, nullptr, 16));
    }
    IDXGIFactory1 *f = nullptr;
    if (FAILED(sys.factory(IID_IDXGIFactory1, reinterpret_cast<void **>(&f)))) return nullptr;
    IMFDXGIDeviceManager *m = nullptr;
    IDXGIAdapter1 *a = nullptr;
    for (UINT i = 0; !m && f->EnumAdapters1(i, &a) == S_OK; i++) {
        DXGI_ADAPTER_DESC1 d;
        ID3D11Device *dev = nullptr;
        if (SUCCEEDED(a->GetDesc1(&d)) && !(d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) && (!vendor || d.VendorId == vendor)
            && SUCCEEDED(sys.device(a, D3D_DRIVER_TYPE_UNKNOWN, nullptr, D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0,
                                    D3D11_SDK_VERSION, &dev, nullptr, nullptr))) {
            ID3D10Multithread *many = nullptr;
            if (as(dev, IID_ID3D10Multithread, &many)) {
                many->SetMultithreadProtected(TRUE);
                many->Release();
            }
            UINT token = 0;
            if (SUCCEEDED(sys.manager(&token, &m)) && FAILED(m->ResetDevice(dev, token))) drop(m);
        }
        drop(dev);
        drop(a);
    }
    f->Release();
    return m;
}

HRESULT ready(Packer *p, UINT32 bps, bool text) {
    IMFAttributes *a = nullptr;
    HRESULT hr = p->mft->GetAttributes(&a);
    if (FAILED(hr)) return hr;
    UINT32 async = 0;
    a->GetUINT32(MF_TRANSFORM_ASYNC, &async);
    hr = async ? a->SetUINT32(MF_TRANSFORM_ASYNC_UNLOCK, TRUE) : E_NOTIMPL;
    a->SetUINT32(MF_LOW_LATENCY, TRUE);
    a->Release();
    if (FAILED(hr)) return hr;
    if (p->manager) {
        hr = p->mft->ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, reinterpret_cast<ULONG_PTR>(p->manager));
        if (FAILED(hr)) return hr;
    }
    // Encoders with one stream each way may leave its number at 0.
    hr = p->mft->GetStreamIDs(1, &p->in_id, 1, &p->out_id);
    if (hr == E_NOTIMPL) p->in_id = p->out_id = 0;
    else if (FAILED(hr)) return hr;
    if (!as(p->mft, IID_ICodecAPI, &p->knobs)) p->knobs = nullptr;
    // Live video: a steady speed, no pictures packed out of order, and key
    // frames only when asked. Encoders without one of these still work.
    knob(p, CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_CBR);
    knob(p, CODECAPI_AVEncCommonMeanBitRate, bps);
    knob_on(p, CODECAPI_AVLowLatencyMode, true);
    knob(p, CODECAPI_AVEncMPVDefaultBPictureCount, 0);
    knob(p, CODECAPI_AVEncMPVGOPSize, p->fps * 3600);
    knob(p, CODECAPI_AVEncCommonQualityVsSpeed, text ? 66 : 33);
    hr = set_out(p, bps);
    if (SUCCEEDED(hr)) hr = set_in(p);
    if (FAILED(hr)) return hr;
    IMFMediaEventGenerator *g = nullptr;
    if (!as(p->mft, IID_IMFMediaEventGenerator, &g)) return E_NOINTERFACE;
    p->ears = new_ears(g);
    g->Release();
    if (!p->ears) return E_OUTOFMEMORY;
    p->ears->listen();
    p->mft->ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
    hr = p->mft->ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
    if (SUCCEEDED(hr)) hr = p->mft->ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
    read_head(p);
    return hr;
}

HRESULT keep(Packer *p, IMFSample *s) {
    IMFMediaBuffer *b = nullptr;
    HRESULT hr = s->ConvertToContiguousBuffer(&b);
    if (FAILED(hr)) return hr;
    BYTE *data = nullptr;
    DWORD len = 0;
    hr = b->Lock(&data, nullptr, &len);
    if (SUCCEEDED(hr)) {
        if (len > p->out_room) {
            auto *more = static_cast<BYTE *>(std::realloc(p->out, len));
            if (more) {
                p->out = more;
                p->out_room = len;
            }
        }
        if (len && len <= p->out_room) {
            std::memcpy(p->out, data, len);
            p->out_len = len;
        } else {
            hr = E_FAIL;
        }
        b->Unlock();
    }
    b->Release();
    return hr;
}

// Take the packed picture that's ready. S_FALSE: only a change of type.
HRESULT collect(Packer *p, LONGLONG *at, bool *key) {
    MFT_OUTPUT_STREAM_INFO info = {};
    HRESULT hr = p->mft->GetOutputStreamInfo(p->out_id, &info);
    if (FAILED(hr)) return hr;
    MFT_OUTPUT_DATA_BUFFER d = {};
    d.dwStreamID = p->out_id;
    if (!(info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES))) {
        IMFMediaBuffer *b = nullptr;
        const DWORD room = info.cbSize ? info.cbSize : p->w * p->h * 3 / 2;
        hr = p->sys.sample(&d.pSample);
        if (SUCCEEDED(hr)) hr = p->sys.buffer(room, &b);
        if (SUCCEEDED(hr)) hr = d.pSample->AddBuffer(b);
        drop(b);
    }
    DWORD status = 0;
    if (SUCCEEDED(hr)) hr = p->mft->ProcessOutput(0, 1, &d, &status);
    if (hr == MF_E_TRANSFORM_STREAM_CHANGE) {
        IMFMediaType *t = nullptr;
        hr = p->mft->GetOutputAvailableType(p->out_id, 0, &t);
        if (SUCCEEDED(hr)) hr = p->mft->SetOutputType(p->out_id, t, 0);
        drop(t);
        read_head(p);
        if (SUCCEEDED(hr)) hr = S_FALSE;
    } else if (SUCCEEDED(hr) && d.pSample) {
        UINT32 clean = 0;
        *at = 0;
        d.pSample->GetSampleTime(at);
        d.pSample->GetUINT32(MFSampleExtension_CleanPoint, &clean);
        *key = clean != 0;
        hr = keep(p, d.pSample);
        if (!p->head_len) read_head(p);
    } else if (SUCCEEDED(hr)) {
        hr = E_FAIL;
    }
    drop(d.pSample);
    if (d.pEvents) d.pEvents->Release();
    return hr;
}

HRESULT picture(Packer *p, const BYTE *y, const BYTE *u, const BYTE *v, IMFSample **out) {
    const DWORD size = p->w * p->h * 3 / 2;
    IMFMediaBuffer *b = nullptr;
    BYTE *to = nullptr;
    HRESULT hr = p->sys.buffer(size, &b);
    if (SUCCEEDED(hr)) hr = b->Lock(&to, nullptr, nullptr);
    if (SUCCEEDED(hr)) {
        const size_t whole = static_cast<size_t>(p->w) * p->h;
        std::memcpy(to, y, whole);
        for (size_t i = 0; i < whole / 4; i++) {
            to[whole + 2 * i] = u[i];
            to[whole + 2 * i + 1] = v[i];
        }
        b->Unlock();
        hr = b->SetCurrentLength(size);
    }
    if (SUCCEEDED(hr)) hr = p->sys.sample(out);
    if (SUCCEEDED(hr)) hr = (*out)->AddBuffer(b);
    drop(b);
    if (FAILED(hr)) drop(*out);
    return hr;
}

// One picture in, the same one out.
bool pack(Packer *p, const BYTE *y, const BYTE *u, const BYTE *v, UINT32 ticks, bool want_key, bool *key, DWORD wait) {
    const LONGLONG step = kSecond / p->fps;
    p->at += step * (ticks ? ticks : 1);
    if (!p->ears->take(p->ears->wants, wait)) return false;
    IMFSample *s = nullptr;
    if (FAILED(picture(p, y, u, v, &s))) return false;
    s->SetSampleTime(p->at);
    s->SetSampleDuration(step);
    if (want_key || p->fresh) knob(p, CODECAPI_AVEncVideoForceKeyFrame, 1);
    p->fresh = false;
    const HRESULT hr = p->mft->ProcessInput(p->in_id, s, 0);
    s->Release();
    if (FAILED(hr)) return false;
    for (int i = 0; i < 4; i++) {
        LONGLONG at = 0;
        if (!p->ears->take(p->ears->has, wait)) return false;
        const HRESULT got = collect(p, &at, key);
        if (got == S_FALSE) continue;
        // An older one: this encoder holds pictures back, no good for live.
        return SUCCEEDED(got) && at + step / 2 >= p->at;
    }
    return false;
}

// Set up one encoder and see that a picture comes through.
Packer *try_one(const System &sys, IMFActivate *made_by, IMFTransform *mft, bool device, UINT32 w, UINT32 h, UINT32 fps, UINT32 bps, bool text, HRESULT *why) {
    auto *p = static_cast<Packer *>(std::calloc(1, sizeof(Packer)));
    if (!p) return nullptr;
    p->sys = sys;
    p->w = w;
    p->h = h;
    p->fps = fps ? fps : 1;
    p->fresh = true;
    HRESULT hr = S_OK;
    if (made_by) {
        p->made_by = made_by;
        made_by->AddRef();
        hr = made_by->ActivateObject(IID_IMFTransform, reinterpret_cast<void **>(&p->mft));
        if (FAILED(hr)) p->mft = nullptr;
    } else {
        p->mft = mft;
        mft->AddRef();
    }
    if (SUCCEEDED(hr) && device) {
        p->manager = manager_for(sys, made_by);
        if (!p->manager) hr = E_NOTIMPL;
    }
    if (SUCCEEDED(hr)) hr = ready(p, bps, text);
    if (SUCCEEDED(hr)) {
        const size_t whole = static_cast<size_t>(w) * h;
        auto *gray = static_cast<BYTE *>(std::malloc(whole));
        bool key = false;
        if (gray) std::memset(gray, 128, whole);
        if (!gray || !pack(p, gray, gray, gray, 1, true, &key, 2000)) hr = E_FAIL;
        std::free(gray);
        // What the caller gives first has to stand on its own.
        p->fresh = true;
    }
    if (FAILED(hr)) {
        *why = hr;
        free_packer(p);
        return nullptr;
    }
    return p;
}

} // namespace

extern "C" {

// Whether Windows knows of a graphics card encoder for AV1. Starts nothing.
int ll_av1_there() {
    const System sys = look_up();
    if (!sys.list) return 0;
    const MFT_REGISTER_TYPE_INFO in = {MFMediaType_Video, MFVideoFormat_NV12}, out = {MFMediaType_Video, MFVideoFormat_AV1};
    IMFActivate **found = nullptr;
    UINT32 n = 0;
    if (FAILED(sys.list(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER, &in, &out, &found, &n))) return 0;
    for (UINT32 i = 0; i < n; i++) found[i]->Release();
    CoTaskMemFree(found);
    return n > 0;
}

// An AV1 encoder of this PC's graphics card, or null; `why` then says so in
// a few plain words. w and h suit every card (multiples of 64 and 16).
void *ll_av1_new(UINT32 w, UINT32 h, UINT32 fps, UINT32 bps, int text, char *why, size_t why_room) {
    const System sys = look_up();
    if (!sys.list || !sys.media_type || !sys.buffer || !sys.sample) {
        std::snprintf(why, why_room, "this Windows has no Media Foundation");
        return nullptr;
    }
    const MFT_REGISTER_TYPE_INFO in = {MFMediaType_Video, MFVideoFormat_NV12}, out = {MFMediaType_Video, MFVideoFormat_AV1};
    Packer *p = nullptr;
    HRESULT bad = S_OK;
    // First sharing a graphics device with the encoder, then without. Listed
    // anew each time: an encoder that was shut down may not start again.
    for (int device = 1; !p && device >= 0; device--) {
        IMFActivate **found = nullptr;
        UINT32 n = 0;
        const HRESULT hr = sys.list(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER, &in, &out, &found, &n);
        if (FAILED(hr) || !n) {
            std::snprintf(why, why_room, "no graphics card here packs AV1");
            CoTaskMemFree(found);
            return nullptr;
        }
        for (UINT32 i = 0; i < n; i++) {
            HRESULT this_one = E_FAIL;
            if (!p) p = try_one(sys, found[i], nullptr, device != 0, w, h, fps, bps, text != 0, &this_one);
            if (!p && SUCCEEDED(bad)) bad = this_one;
            found[i]->Release();
        }
        CoTaskMemFree(found);
    }
    if (!p) std::snprintf(why, why_room, "the graphics card's encoder didn't start (%08lx)", static_cast<unsigned long>(bad));
    return p;
}

// The same with an encoder given by the caller: for tests.
void *ll_av1_over(IUnknown *encoder, UINT32 w, UINT32 h, UINT32 fps, UINT32 bps) {
    IMFTransform *t = nullptr;
    HRESULT why = S_OK;
    if (!as(encoder, IID_IMFTransform, &t)) return nullptr;
    Packer *p = try_one(look_up(), nullptr, t, false, w, h, fps, bps, false, &why);
    t->Release();
    return p;
}

// Bytes packed, at *out until the next call; 0 when it couldn't.
size_t ll_av1_pack(void *packer, const BYTE *y, const BYTE *u, const BYTE *v, UINT32 ticks, int want_key, const BYTE **out, int *is_key) {
    auto *p = static_cast<Packer *>(packer);
    bool key = false;
    if (!pack(p, y, u, v, ticks, want_key != 0, &key, 500)) return 0;
    *out = p->out;
    *is_key = key;
    return p->out_len;
}

// The sequence header when the encoder keeps it apart, else 0 bytes.
size_t ll_av1_head(void *packer, const BYTE **out) {
    auto *p = static_cast<Packer *>(packer);
    *out = p->head;
    return p->head_len;
}

// The times pictures are given follow `fps`, so the speed holds.
int ll_av1_speed(void *packer, UINT32 bps, UINT32 fps) {
    auto *p = static_cast<Packer *>(packer);
    if (fps) p->fps = fps;
    return knob(p, CODECAPI_AVEncCommonMeanBitRate, bps);
}

void ll_av1_free(void *packer) { free_packer(static_cast<Packer *>(packer)); }

} // extern "C"
