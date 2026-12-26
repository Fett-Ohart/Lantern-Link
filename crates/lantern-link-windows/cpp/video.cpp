// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// The parts of Windows' video that are COM: reading a screen or window
// (Windows.Graphics.Capture, Windows 10 version 1903 and newer), cameras
// (Media Foundation) and drawing pictures with the graphics card
// (Direct2D). In C++ because Windows' own headers describe these exactly.
// Written from Microsoft's public documentation; the few interfaces MinGW's
// headers lack are declared below from there too.
//
// Every system file is opened when it's first needed, so the app still
// starts where one is missing (Windows N has no Media Foundation), and says
// so or uses the older way (src/video_win.rs).

#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <d2d1.h>
#include <d3d11.h>
#include <dxgi.h>
#include <initguid.h>
#include <inspectable.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <winstring.h>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <initializer_list>

namespace {

// ---- Small helpers --------------------------------------------------------

template <class T> void drop(T *&p) {
    if (p) p->Release();
    p = nullptr;
}

template <class F> F find(const wchar_t *dll, const char *name) {
    HMODULE m = LoadLibraryExW(dll, nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    return m ? reinterpret_cast<F>(reinterpret_cast<void *>(GetProcAddress(m, name))) : nullptr;
}

constexpr int kMaxSide = 16384;

// Windows' functions, looked up once by ll_win_setup before any other thread
// can ask (so there's no need for the C++ library's locks).
struct System {
    HRESULT(WINAPI *ro_init)(int);
    HRESULT(WINAPI *text_new)(PCNZWCH, UINT32, HSTRING *);
    HRESULT(WINAPI *text_free)(HSTRING);
    HRESULT(WINAPI *factory)(HSTRING, REFIID, void **);
    decltype(&D3D11CreateDevice) d3d_device;
    HRESULT(WINAPI *d3d_wrap)(IDXGIDevice *, IInspectable **);
    HRESULT(WINAPI *d2d_factory)(D2D1_FACTORY_TYPE, REFIID, const D2D1_FACTORY_OPTIONS *, void **);
    decltype(&MFCreateAttributes) mf_attributes;
    decltype(&MFCreateMediaType) mf_media_type;
    decltype(&MFEnumDeviceSources) mf_list;
    decltype(&MFCreateSourceReaderFromMediaSource) mf_reader;
    bool mf_ok;
};
System sys;

// ---- Windows.Graphics.Capture ----------------------------------------------


const GUID kItemInterop = {0x3628e81b, 0x3cac, 0x4c60, {0xb7, 0xf4, 0x23, 0xce, 0x0e, 0x0c, 0x33, 0x56}};
const GUID kItem = {0x79c3f95b, 0x31f7, 0x4ec2, {0xa4, 0x64, 0x63, 0x2e, 0xf5, 0xd3, 0x07, 0x60}};
const GUID kPoolStatics2 = {0x589b103f, 0x6bbc, 0x5df5, {0xa9, 0x91, 0x02, 0xe2, 0x8b, 0x3b, 0x66, 0xd5}};
const GUID kD3dDevice = {0xa37624ab, 0x8d5f, 0x4650, {0x9d, 0x3e, 0x9e, 0xae, 0x3d, 0x9b, 0xc6, 0x70}};
const GUID kDxgiAccess = {0xa9b3d012, 0x3df2, 0x4ee3, {0xb8, 0xd1, 0x86, 0x95, 0xf4, 0x57, 0xd3, 0xc1}};
const GUID kClosable = {0x30d5a829, 0x7fa4, 0x4026, {0x83, 0xbb, 0xd7, 0x5b, 0xae, 0x4e, 0xa9, 0x9e}};

} // namespace

// Not in a nameless namespace: the compiler would then be sure that nothing
// implements these, and leave out every call to them.
namespace lantern_win {

struct Size2 { INT32 w, h; };

struct ItemInterop : IUnknown {
    virtual HRESULT STDMETHODCALLTYPE CreateForWindow(HWND, REFIID, void **) = 0;
    virtual HRESULT STDMETHODCALLTYPE CreateForMonitor(HMONITOR, REFIID, void **) = 0;
};
struct Item : IInspectable {
    virtual HRESULT STDMETHODCALLTYPE get_DisplayName(HSTRING *) = 0;
    virtual HRESULT STDMETHODCALLTYPE get_Size(Size2 *) = 0;
};
struct Frame : IInspectable {
    virtual HRESULT STDMETHODCALLTYPE get_Surface(IInspectable **) = 0;
    virtual HRESULT STDMETHODCALLTYPE get_SystemRelativeTime(INT64 *) = 0;
    virtual HRESULT STDMETHODCALLTYPE get_ContentSize(Size2 *) = 0;
};
struct Session : IInspectable {
    virtual HRESULT STDMETHODCALLTYPE StartCapture() = 0;
};
struct Pool : IInspectable {
    virtual HRESULT STDMETHODCALLTYPE Recreate(IInspectable *device, INT32 format, INT32 buffers, Size2 size) = 0;
    virtual HRESULT STDMETHODCALLTYPE TryGetNextFrame(Frame **) = 0;
    virtual HRESULT STDMETHODCALLTYPE add_FrameArrived(void *, INT64 *) = 0;
    virtual HRESULT STDMETHODCALLTYPE remove_FrameArrived(INT64) = 0;
    virtual HRESULT STDMETHODCALLTYPE CreateCaptureSession(Item *, Session **) = 0;
};
struct PoolStatics2 : IInspectable {
    virtual HRESULT STDMETHODCALLTYPE CreateFreeThreaded(IInspectable *device, INT32 format, INT32 buffers, Size2 size, Pool **) = 0;
};
struct DxgiAccess : IUnknown {
    virtual HRESULT STDMETHODCALLTYPE GetInterface(REFIID, void **) = 0;
};
struct Closable : IInspectable {
    virtual HRESULT STDMETHODCALLTYPE Close() = 0;
};

} // namespace lantern_win

namespace {

using namespace lantern_win;

// DirectXPixelFormat.B8G8R8A8UIntNormalized: blue first, four bytes.
constexpr INT32 kBgra = 87;

void close_it(IInspectable *p) {
    Closable *c = nullptr;
    if (p && SUCCEEDED(p->QueryInterface(kClosable, reinterpret_cast<void **>(&c)))) {
        c->Close();
        c->Release();
    }
}

HRESULT factory(const wchar_t *name, REFIID iid, void **out) {
    if (!sys.text_new || !sys.text_free || !sys.factory) return E_NOTIMPL;
    HSTRING s = nullptr;
    HRESULT hr = sys.text_new(name, static_cast<UINT32>(wcslen(name)), &s);
    if (FAILED(hr)) return hr;
    hr = sys.factory(s, iid, out);
    sys.text_free(s);
    return hr;
}

struct Capture {
    ID3D11Device *device = nullptr;
    ID3D11DeviceContext *context = nullptr;
    IInspectable *shared = nullptr;   // the same device, as WinRT knows it
    Item *item = nullptr;
    Pool *pool = nullptr;
    Session *session = nullptr;
    ID3D11Texture2D *copy = nullptr;  // where the processor can read it
    Size2 size{0, 0}, copy_size{0, 0};
    bool held = false;                // `copy` has a picture not given yet
};

void free_capture(Capture *c) {
    if (!c) return;
    close_it(c->session);
    close_it(c->pool);
    drop(c->session);
    drop(c->pool);
    drop(c->item);
    drop(c->copy);
    close_it(c->shared);
    drop(c->shared);
    drop(c->context);
    drop(c->device);
    std::free(c);
}

bool open_device(Capture *c) {
    if (!sys.d3d_device || !sys.d3d_wrap) return false;
    HRESULT hr = E_FAIL;
    for (const auto kind : {D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP}) {
        hr = sys.d3d_device(nullptr, kind, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0, D3D11_SDK_VERSION, &c->device, nullptr, &c->context);
        if (SUCCEEDED(hr)) break;
    }
    if (FAILED(hr)) return false;
    IDXGIDevice *dxgi = nullptr;
    if (FAILED(c->device->QueryInterface(IID_IDXGIDevice, reinterpret_cast<void **>(&dxgi)))) return false;
    IInspectable *plain = nullptr;
    hr = sys.d3d_wrap(dxgi, &plain);
    dxgi->Release();
    if (FAILED(hr) || !plain) return false;
    hr = plain->QueryInterface(kD3dDevice, reinterpret_cast<void **>(&c->shared));
    plain->Release();
    return SUCCEEDED(hr) && c->shared;
}

// Copy the picture that's held out. It stays held when `room` is too small:
// a still window gives only one, and that one must not be lost.
int give(Capture *c, std::uint8_t *out, std::size_t room, std::uint32_t *w, std::uint32_t *h) {
    if (!c->held) return 0;
    const Size2 s = c->copy_size;
    const std::size_t row = static_cast<std::size_t>(s.w) * 4, need = row * static_cast<std::size_t>(s.h);
    *w = static_cast<std::uint32_t>(s.w);
    *h = static_cast<std::uint32_t>(s.h);
    if (need > room) return 2;
    c->held = false;
    D3D11_MAPPED_SUBRESOURCE m{};
    if (FAILED(c->context->Map(c->copy, 0, D3D11_MAP_READ, 0, &m))) return 0;
    const bool ok = m.pData && m.RowPitch >= row;
    if (ok) {
        for (INT32 y = 0; y < s.h; y++) std::memcpy(out + row * static_cast<std::size_t>(y), static_cast<const std::uint8_t *>(m.pData) + static_cast<std::size_t>(m.RowPitch) * static_cast<std::size_t>(y), row);
    }
    c->context->Unmap(c->copy, 0);
    return ok ? 1 : 0;
}

bool good_size(Size2 s) { return s.w > 0 && s.h > 0 && s.w <= kMaxSide && s.h <= kMaxSide; }

} // namespace

extern "C" {

// Once, before anything else here.
void ll_win_setup() {
    sys.ro_init = find<decltype(sys.ro_init)>(L"combase.dll", "RoInitialize");
    sys.text_new = find<decltype(sys.text_new)>(L"combase.dll", "WindowsCreateString");
    sys.text_free = find<decltype(sys.text_free)>(L"combase.dll", "WindowsDeleteString");
    sys.factory = find<decltype(sys.factory)>(L"combase.dll", "RoGetActivationFactory");
    sys.d3d_device = find<decltype(sys.d3d_device)>(L"d3d11.dll", "D3D11CreateDevice");
    sys.d3d_wrap = find<decltype(sys.d3d_wrap)>(L"d3d11.dll", "CreateDirect3D11DeviceFromDXGIDevice");
    sys.d2d_factory = find<decltype(sys.d2d_factory)>(L"d2d1.dll", "D2D1CreateFactory");
    const auto start = find<decltype(&MFStartup)>(L"mfplat.dll", "MFStartup");
    sys.mf_attributes = find<decltype(sys.mf_attributes)>(L"mfplat.dll", "MFCreateAttributes");
    sys.mf_media_type = find<decltype(sys.mf_media_type)>(L"mfplat.dll", "MFCreateMediaType");
    sys.mf_list = find<decltype(sys.mf_list)>(L"mf.dll", "MFEnumDeviceSources");
    sys.mf_reader = find<decltype(sys.mf_reader)>(L"mfreadwrite.dll", "MFCreateSourceReaderFromMediaSource");
    // Never shut down: it's used until the app ends.
    sys.mf_ok = start && sys.mf_attributes && sys.mf_media_type && sys.mf_list && sys.mf_reader && SUCCEEDED(start(MF_VERSION, MFSTARTUP_LITE));
}

// For each thread that reads or draws: COM, free-threaded.
void ll_win_thread_start() {
    if (!sys.ro_init || FAILED(sys.ro_init(1))) CoInitializeEx(nullptr, COINIT_MULTITHREADED);
}

// Read a window or a whole screen. Null when this Windows can't do it this
// way; the caller then uses the older one.
void *ll_wgc_new(HWND window, HMONITOR screen) {
    auto *c = static_cast<Capture *>(std::calloc(1, sizeof(Capture)));
    if (!c) return nullptr;
    ItemInterop *interop = nullptr;
    PoolStatics2 *pools = nullptr;
    bool ok = SUCCEEDED(factory(L"Windows.Graphics.Capture.GraphicsCaptureItem", kItemInterop, reinterpret_cast<void **>(&interop)))
        && SUCCEEDED(factory(L"Windows.Graphics.Capture.Direct3D11CaptureFramePool", kPoolStatics2, reinterpret_cast<void **>(&pools)));
    if (ok) {
        void **out = reinterpret_cast<void **>(&c->item);
        ok = SUCCEEDED(window ? interop->CreateForWindow(window, kItem, out) : interop->CreateForMonitor(screen, kItem, out)) && c->item
            && SUCCEEDED(c->item->get_Size(&c->size)) && good_size(c->size) && open_device(c)
            && SUCCEEDED(pools->CreateFreeThreaded(c->shared, kBgra, 2, c->size, &c->pool)) && c->pool
            && SUCCEEDED(c->pool->CreateCaptureSession(c->item, &c->session)) && c->session
            && SUCCEEDED(c->session->StartCapture());
    }
    drop(interop);
    drop(pools);
    if (!ok) {
        free_capture(c);
        return nullptr;
    }
    return c;
}

// The newest picture since the last call. 1: copied out (four bytes a dot,
// blue first, no gaps), 0: nothing new, -1: it stopped working, 2: `room`
// is too small; *w and *h say the size needed.
int ll_wgc_take(void *handle, std::uint8_t *out, std::size_t room, std::uint32_t *w, std::uint32_t *h) {
    auto *c = static_cast<Capture *>(handle);
    Frame *f = nullptr;
    // Only the newest counts.
    for (;;) {
        Frame *next = nullptr;
        const HRESULT hr = c->pool->TryGetNextFrame(&next);
        if (FAILED(hr) || !next) break;
        if (f) {
            close_it(f);
            f->Release();
        }
        f = next;
    }
    if (!f) return FAILED(c->device->GetDeviceRemovedReason()) ? -1 : give(c, out, room, w, h);
    Size2 now{0, 0};
    IInspectable *surface = nullptr;
    DxgiAccess *access = nullptr;
    ID3D11Texture2D *picture = nullptr;
    if (SUCCEEDED(f->get_ContentSize(&now)) && good_size(now) && SUCCEEDED(f->get_Surface(&surface)) && surface
        && SUCCEEDED(surface->QueryInterface(kDxgiAccess, reinterpret_cast<void **>(&access)))
        && SUCCEEDED(access->GetInterface(IID_ID3D11Texture2D, reinterpret_cast<void **>(&picture)))) {
        D3D11_TEXTURE2D_DESC d;
        picture->GetDesc(&d);
        // A window that just grew: this picture still has the old size, and
        // only what's really in it may be read.
        Size2 s{now.w < static_cast<INT32>(d.Width) ? now.w : static_cast<INT32>(d.Width), now.h < static_cast<INT32>(d.Height) ? now.h : static_cast<INT32>(d.Height)};
        if (!c->copy || c->copy_size.w != s.w || c->copy_size.h != s.h) {
            drop(c->copy);
            D3D11_TEXTURE2D_DESC t{};
            t.Width = static_cast<UINT>(s.w);
            t.Height = static_cast<UINT>(s.h);
            t.MipLevels = t.ArraySize = 1;
            t.Format = d.Format;
            t.SampleDesc.Count = 1;
            t.Usage = D3D11_USAGE_STAGING;
            t.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
            if (FAILED(c->device->CreateTexture2D(&t, nullptr, &c->copy))) c->copy = nullptr;
            c->copy_size = s;
        }
        c->held = c->copy != nullptr;
        if (c->copy) {
            const D3D11_BOX box{0, 0, 0, static_cast<UINT>(s.w), static_cast<UINT>(s.h), 1};
            c->context->CopySubresourceRegion(c->copy, 0, 0, 0, 0, picture, 0, &box);
        }
    }
    drop(picture);
    drop(access);
    drop(surface);
    close_it(f);
    f->Release();
    // From the next picture on, the new size.
    if (good_size(now) && (now.w != c->size.w || now.h != c->size.h)) {
        c->size = now;
        if (FAILED(c->pool->Recreate(c->shared, kBgra, 2, now))) return -1;
    }
    if (FAILED(c->device->GetDeviceRemovedReason())) return -1;
    return give(c, out, room, w, h);
}

void ll_wgc_free(void *handle) { free_capture(static_cast<Capture *>(handle)); }

// ---- Cameras ----------------------------------------------------------------

} // extern "C"

namespace {

struct Camera {
    IMFMediaSource *source = nullptr;
    IMFSourceReader *reader = nullptr;
    UINT32 w = 0, h = 0;
    LONG stride = 0;  // below zero: the bottom row comes first
};

constexpr DWORD kVideo = static_cast<DWORD>(MF_SOURCE_READER_FIRST_VIDEO_STREAM);

void free_camera(Camera *c) {
    if (!c) return;
    drop(c->reader);
    if (c->source) c->source->Shutdown();
    drop(c->source);
    std::free(c);
}

void pair(IMFAttributes *a, const GUID &key, UINT32 *x, UINT32 *y) {
    UINT64 v = 0;
    *x = *y = 0;
    if (SUCCEEDED(a->GetUINT64(key, &v))) {
        *x = static_cast<UINT32>(v >> 32);
        *y = static_cast<UINT32>(v);
    }
}

// The size and stride of what the reader gives now.
bool read_shape(Camera *c) {
    IMFMediaType *t = nullptr;
    if (FAILED(c->reader->GetCurrentMediaType(kVideo, &t))) return false;
    pair(t, MF_MT_FRAME_SIZE, &c->w, &c->h);
    UINT32 s = 0;
    c->stride = SUCCEEDED(t->GetUINT32(MF_MT_DEFAULT_STRIDE, &s)) ? static_cast<LONG>(static_cast<INT32>(s)) : static_cast<LONG>(c->w * 4);
    t->Release();
    return c->w > 0 && c->h > 0 && c->w <= 8192 && c->h <= 8192;
}

// Pick what the camera gives: up to 1920 x 1080, at 24 a second or more
// where it can, then the largest, then the smoothest (up to 60).
void pick_mode(Camera *c) {
    IMFMediaType *best = nullptr;
    std::uint64_t best_score = 0;
    for (DWORD i = 0; i < 1000; i++) {
        IMFMediaType *t = nullptr;
        if (FAILED(c->reader->GetNativeMediaType(kVideo, i, &t))) break;
        UINT32 w, h, up, down;
        pair(t, MF_MT_FRAME_SIZE, &w, &h);
        pair(t, MF_MT_FRAME_RATE, &up, &down);
        const UINT32 fps = down ? up / down : 0;
        std::uint64_t score = 0;
        if (w && h && w <= 1920 && h <= 1200) {
            score = 1 + static_cast<std::uint64_t>(w) * h * 100 + (fps < 60 ? fps : 60);
            if (fps >= 24) score += 1ull << 40;
        }
        if (score > best_score) {
            best_score = score;
            drop(best);
            best = t;
        } else {
            t->Release();
        }
    }
    if (best) {
        c->reader->SetCurrentMediaType(kVideo, nullptr, best);
        best->Release();
    }
}

// Every camera Windows knows; each has to be released, and the list freed.
bool all_cameras(IMFActivate ***list, UINT32 *n) {
    IMFAttributes *a = nullptr;
    *list = nullptr;
    *n = 0;
    if (!sys.mf_ok || FAILED(sys.mf_attributes(&a, 1))) return false;
    HRESULT hr = a->SetGUID(MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID);
    if (SUCCEEDED(hr)) hr = sys.mf_list(a, list, n);
    a->Release();
    return SUCCEEDED(hr);
}

} // namespace

extern "C" {

// Tell `each` the id and name of every camera. 0 when Windows can't say.
int ll_cam_list(void (*each)(void *ctx, const wchar_t *id, const wchar_t *name), void *ctx) {
    IMFActivate **list = nullptr;
    UINT32 n = 0;
    if (!all_cameras(&list, &n)) return 0;
    for (UINT32 i = 0; i < n; i++) {
        WCHAR *id = nullptr, *name = nullptr;
        UINT32 len = 0;
        if (SUCCEEDED(list[i]->GetAllocatedString(MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, &id, &len))) {
            list[i]->GetAllocatedString(MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &name, &len);
            each(ctx, id, name ? name : L"");
        }
        CoTaskMemFree(id);
        CoTaskMemFree(name);
        list[i]->Release();
    }
    CoTaskMemFree(list);
    return 1;
}

// *why: 1 Windows doesn't allow it (its camera privacy switch), 2 another
// app is using it, 3 anything else.
void *ll_cam_open(const wchar_t *id, int *why) {
    *why = 3;
    IMFActivate **list = nullptr;
    UINT32 n = 0;
    if (!all_cameras(&list, &n)) return nullptr;
    auto *c = static_cast<Camera *>(std::calloc(1, sizeof(Camera)));
    HRESULT hr = E_FAIL;
    for (UINT32 i = 0; i < n; i++) {
        WCHAR *its = nullptr;
        UINT32 len = 0;
        if (c && !c->source && SUCCEEDED(list[i]->GetAllocatedString(MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, &its, &len)) && wcscmp(its, id) == 0) {
            hr = list[i]->ActivateObject(IID_IMFMediaSource, reinterpret_cast<void **>(&c->source));
            if (FAILED(hr)) c->source = nullptr;
        }
        CoTaskMemFree(its);
        list[i]->Release();
    }
    CoTaskMemFree(list);
    if (!c) return nullptr;
    IMFAttributes *opts = nullptr;
    if (SUCCEEDED(hr)) hr = sys.mf_attributes(&opts, 1);
    // Windows unpacks and turns the camera's own format into plain colors.
    if (SUCCEEDED(hr)) hr = opts->SetUINT32(MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, TRUE);
    if (SUCCEEDED(hr)) hr = sys.mf_reader(c->source, opts, &c->reader);
    drop(opts);
    IMFMediaType *want = nullptr;
    if (SUCCEEDED(hr)) {
        pick_mode(c);
        hr = sys.mf_media_type(&want);
    }
    if (SUCCEEDED(hr)) hr = want->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video);
    if (SUCCEEDED(hr)) hr = want->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_RGB32);
    if (SUCCEEDED(hr)) hr = c->reader->SetCurrentMediaType(kVideo, nullptr, want);
    drop(want);
    if (SUCCEEDED(hr) && !read_shape(c)) hr = E_FAIL;
    if (SUCCEEDED(hr)) {
        // A camera another app is using only says so at its first picture.
        DWORD stream = 0, flags = 0;
        LONGLONG at = 0;
        IMFSample *first = nullptr;
        hr = c->reader->ReadSample(kVideo, 0, &stream, &flags, &at, &first);
        drop(first);
        if (SUCCEEDED(hr) && (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) && !read_shape(c)) hr = E_FAIL;
    }
    if (FAILED(hr)) {
        // 0xC00D3704 is MF_E_HW_MFT_FAILED_START_STREAMING, 0xC00D3EA3
        // MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED.
        *why = hr == E_ACCESSDENIED ? 1 : (hr == static_cast<HRESULT>(0xC00D3704L) || hr == static_cast<HRESULT>(0xC00D3EA3L) || hr == HRESULT_FROM_WIN32(ERROR_BUSY) || hr == HRESULT_FROM_WIN32(ERROR_SHARING_VIOLATION)) ? 2 : 3;
        free_camera(c);
        return nullptr;
    }
    return c;
}

// The next picture, waiting for it (about one picture's time). 1: copied
// out (top row first, no gaps), 0: none this time, -1: the camera has gone
// or was taken over, 2: `room` is too small; *w and *h say the size.
int ll_cam_take(void *handle, std::uint8_t *out, std::size_t room, std::uint32_t *w, std::uint32_t *h) {
    auto *c = static_cast<Camera *>(handle);
    *w = c->w;
    *h = c->h;
    const std::size_t row = static_cast<std::size_t>(c->w) * 4, need = row * c->h;
    if (need > room) return 2;
    DWORD stream = 0, flags = 0;
    LONGLONG at = 0;
    IMFSample *sample = nullptr;
    if (FAILED(c->reader->ReadSample(kVideo, 0, &stream, &flags, &at, &sample)) || (flags & (MF_SOURCE_READERF_ERROR | MF_SOURCE_READERF_ENDOFSTREAM))) {
        drop(sample);
        return -1;
    }
    if (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) {
        drop(sample);
        return read_shape(c) ? 0 : -1;
    }
    if (!sample) return 0;
    int got = 0;
    IMFMediaBuffer *b = nullptr;
    if (SUCCEEDED(sample->ConvertToContiguousBuffer(&b))) {
        IMF2DBuffer *b2 = nullptr;
        BYTE *top = nullptr;
        LONG pitch = 0;
        if (SUCCEEDED(b->QueryInterface(IID_IMF2DBuffer, reinterpret_cast<void **>(&b2)))) {
            // Gives the top row whichever way up it's kept.
            if (SUCCEEDED(b2->Lock2D(&top, &pitch))) {
                if (static_cast<std::size_t>(pitch < 0 ? -pitch : pitch) >= row) {
                    for (UINT32 y = 0; y < c->h; y++) std::memcpy(out + row * y, top + static_cast<std::ptrdiff_t>(pitch) * static_cast<std::ptrdiff_t>(y), row);
                    got = 1;
                }
                b2->Unlock2D();
            }
            b2->Release();
        } else {
            BYTE *p = nullptr;
            DWORD len = 0;
            if (SUCCEEDED(b->Lock(&p, nullptr, &len))) {
                const std::size_t s = static_cast<std::size_t>(c->stride < 0 ? -c->stride : c->stride);
                if (s >= row && s * (c->h - 1) + row <= len) {
                    for (UINT32 y = 0; y < c->h; y++) std::memcpy(out + row * y, p + s * (c->stride < 0 ? c->h - 1 - y : y), row);
                    got = 1;
                }
                b->Unlock();
            }
        }
        b->Release();
    }
    sample->Release();
    return got;
}

void ll_cam_free(void *handle) { free_camera(static_cast<Camera *>(handle)); }

// ---- Showing pictures ----------------------------------------------------------

} // extern "C"

namespace {

struct Screen {
    HWND window;
    ID2D1Factory *factory;
    ID2D1HwndRenderTarget *target;
    ID2D1Bitmap *bitmap;
    UINT32 w, h;
    D2D1_SIZE_U size;
};

} // namespace

extern "C" {

// Draws in `window` with the graphics card. Null where Windows can't.
void *ll_show_new(HWND window) {
    if (!sys.d2d_factory) return nullptr;
    auto *s = static_cast<Screen *>(std::calloc(1, sizeof(Screen)));
    if (!s) return nullptr;
    s->window = window;
    if (FAILED(sys.d2d_factory(D2D1_FACTORY_TYPE_SINGLE_THREADED, IID_ID2D1Factory, nullptr, reinterpret_cast<void **>(&s->factory)))) {
        std::free(s);
        return nullptr;
    }
    return s;
}

// Draw the picture as large as fits, its shape kept, on black. With no new
// pixels (null) the last one is drawn again. 0 when it didn't work.
int ll_show_draw(void *handle, const std::uint8_t *pixels, std::uint32_t w, std::uint32_t h) {
    auto *s = static_cast<Screen *>(handle);
    RECT r{};
    GetClientRect(s->window, &r);
    const D2D1_SIZE_U size{static_cast<UINT32>(r.right > 0 ? r.right : 1), static_cast<UINT32>(r.bottom > 0 ? r.bottom : 1)};
    if (!s->target) {
        D2D1_RENDER_TARGET_PROPERTIES p{};
        p.pixelFormat = {DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE};
        // One of its units is one dot, whatever the screen's scale.
        p.dpiX = p.dpiY = 96.0f;
        const D2D1_HWND_RENDER_TARGET_PROPERTIES hp{s->window, size, D2D1_PRESENT_OPTIONS_IMMEDIATELY};
        if (FAILED(s->factory->CreateHwndRenderTarget(&p, &hp, &s->target))) {
            s->target = nullptr;
            return 0;
        }
    } else {
        // (Not asked with GetPixelSize: compilers don't agree on how a COM
        // function gives back a small struct.)
        if ((s->size.width != size.width || s->size.height != size.height) && FAILED(s->target->Resize(&size))) return 0;
    }
    s->size = size;
    if (pixels && w > 0 && h > 0) {
        if (!s->bitmap || s->w != w || s->h != h) {
            drop(s->bitmap);
            const D2D1_BITMAP_PROPERTIES bp{{DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE}, 96.0f, 96.0f};
            const D2D1_SIZE_U bs{w, h};
            if (FAILED(s->target->CreateBitmap(bs, pixels, w * 4, &bp, &s->bitmap))) {
                s->bitmap = nullptr;
                return 0;
            }
            s->w = w;
            s->h = h;
        } else if (FAILED(s->bitmap->CopyFromMemory(nullptr, pixels, w * 4))) {
            return 0;
        }
    }
    s->target->BeginDraw();
    const D2D1_COLOR_F black{0.0f, 0.0f, 0.0f, 1.0f};
    s->target->Clear(&black);
    if (s->bitmap) {
        const float fw = static_cast<float>(size.width), fh = static_cast<float>(size.height);
        const float bw = static_cast<float>(s->w), bh = static_cast<float>(s->h);
        const float k = fw / bw < fh / bh ? fw / bw : fh / bh;
        const float x = (fw - bw * k) / 2, y = (fh - bh * k) / 2;
        const D2D1_RECT_F to{x, y, x + bw * k, y + bh * k};
        s->target->DrawBitmap(s->bitmap, &to, 1.0f, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, nullptr);
    }
    if (FAILED(s->target->EndDraw())) {
        // The graphics card was reset: everything is made again next time.
        drop(s->bitmap);
        drop(s->target);
        return 0;
    }
    return 1;
}

void ll_show_free(void *handle) {
    auto *s = static_cast<Screen *>(handle);
    if (!s) return;
    drop(s->bitmap);
    drop(s->target);
    drop(s->factory);
    std::free(s);
}

}
