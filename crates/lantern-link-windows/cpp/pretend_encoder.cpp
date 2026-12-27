// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// A pretend graphics card encoder, for the tests of cpp/av1.cpp: it follows
// the rules Microsoft sets for one, but "packs" a picture as a few bytes
// that tell what it was given. Never part of the app itself.

#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <initguid.h>
#include <codecapi.h>
#include <mfapi.h>
#include <mferror.h>
#include <mfidl.h>
#include <mftransform.h>
#include <strmif.h>
#include <cstdlib>
#include <cstring>
#include <new>

namespace {

template <class F> F find(const char *name) {
    return reinterpret_cast<F>(reinterpret_cast<void *>(GetProcAddress(LoadLibraryW(L"mfplat.dll"), name)));
}

volatile LONG alive = 0;

// How it misbehaves.
enum { kGood = 0, kLate = 1, kOwnSamples = 2, kChanges = 4, kSilent = 8, kNoKeys = 16 };

class Pretend final : public IMFTransform, public IMFMediaEventGenerator, public ICodecAPI, public IMFShutdown {
public:
    explicit Pretend(int how) : how_(how) {
        InterlockedIncrement(&alive);
        InitializeCriticalSection(&lock_);
        find<decltype(&MFCreateEventQueue)>("MFCreateEventQueue")(&events_);
        find<decltype(&MFCreateAttributes)>("MFCreateAttributes")(&about_, 4);
        about_->SetUINT32(MF_TRANSFORM_ASYNC, TRUE);
    }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
        if (iid == IID_IUnknown || iid == IID_IMFTransform) *out = static_cast<IMFTransform *>(this);
        else if (iid == IID_IMFMediaEventGenerator) *out = static_cast<IMFMediaEventGenerator *>(this);
        else if (iid == IID_ICodecAPI) *out = static_cast<ICodecAPI *>(this);
        else if (iid == IID_IMFShutdown) *out = static_cast<IMFShutdown *>(this);
        else {
            *out = nullptr;
            return E_NOINTERFACE;
        }
        AddRef();
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return InterlockedIncrement(&refs_); }
    ULONG STDMETHODCALLTYPE Release() override {
        const LONG n = InterlockedDecrement(&refs_);
        if (!n) {
            events_->Release();
            about_->Release();
            if (type_) type_->Release();
            DeleteCriticalSection(&lock_);
            InterlockedDecrement(&alive);
            std::free(this);
        }
        return n;
    }
    // Events
    HRESULT STDMETHODCALLTYPE GetEvent(DWORD f, IMFMediaEvent **e) override { return events_->GetEvent(f, e); }
    HRESULT STDMETHODCALLTYPE BeginGetEvent(IMFAsyncCallback *c, IUnknown *s) override { return events_->BeginGetEvent(c, s); }
    HRESULT STDMETHODCALLTYPE EndGetEvent(IMFAsyncResult *r, IMFMediaEvent **e) override { return events_->EndGetEvent(r, e); }
    HRESULT STDMETHODCALLTYPE QueueEvent(MediaEventType t, REFGUID g, HRESULT s, const PROPVARIANT *v) override { return events_->QueueEventParamVar(t, g, s, v); }
    HRESULT STDMETHODCALLTYPE Shutdown() override { return events_->Shutdown(); }
    HRESULT STDMETHODCALLTYPE GetShutdownStatus(MFSHUTDOWN_STATUS *) override { return E_NOTIMPL; }
    // Knobs
    HRESULT STDMETHODCALLTYPE SetValue(const GUID *k, VARIANT *v) override {
        if (*k == CODECAPI_AVEncCommonMeanBitRate && v->vt == VT_UI4) bps_ = v->ulVal;
        if (*k == CODECAPI_AVEncVideoForceKeyFrame) key_ = !(how_ & kNoKeys);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE IsSupported(const GUID *) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE IsModifiable(const GUID *) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE GetParameterRange(const GUID *, VARIANT *, VARIANT *, VARIANT *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetParameterValues(const GUID *, VARIANT **, ULONG *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetDefaultValue(const GUID *, VARIANT *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetValue(const GUID *, VARIANT *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE RegisterForEvent(const GUID *, LONG_PTR) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE UnregisterForEvent(const GUID *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE SetAllDefaults() override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE SetValueWithNotify(const GUID *, VARIANT *, GUID **, ULONG *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE SetAllDefaultsWithNotify(GUID **, ULONG *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetAllSettings(IStream *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE SetAllSettings(IStream *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE SetAllSettingsWithNotify(IStream *, GUID **, ULONG *) override { return E_NOTIMPL; }
    // Streams
    HRESULT STDMETHODCALLTYPE GetStreamLimits(DWORD *, DWORD *, DWORD *, DWORD *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetStreamCount(DWORD *i, DWORD *o) override { *i = *o = 1; return S_OK; }
    HRESULT STDMETHODCALLTYPE GetStreamIDs(DWORD, DWORD *, DWORD, DWORD *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetInputStreamInfo(DWORD, MFT_INPUT_STREAM_INFO *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetOutputStreamInfo(DWORD, MFT_OUTPUT_STREAM_INFO *i) override {
        *i = {};
        i->dwFlags = how_ & kOwnSamples ? 0 : MFT_OUTPUT_STREAM_PROVIDES_SAMPLES;
        i->cbSize = 64;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetAttributes(IMFAttributes **a) override { about_->AddRef(); *a = about_; return S_OK; }
    HRESULT STDMETHODCALLTYPE GetInputStreamAttributes(DWORD, IMFAttributes **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetOutputStreamAttributes(DWORD, IMFAttributes **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE DeleteInputStream(DWORD) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE AddInputStreams(DWORD, DWORD *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetInputAvailableType(DWORD, DWORD, IMFMediaType **) override { return MF_E_NO_MORE_TYPES; }
    HRESULT STDMETHODCALLTYPE GetOutputAvailableType(DWORD, DWORD, IMFMediaType **t) override { type_->AddRef(); *t = type_; return S_OK; }
    HRESULT STDMETHODCALLTYPE SetInputType(DWORD, IMFMediaType *t, DWORD) override {
        UINT32 unlocked = 0;
        about_->GetUINT32(MF_TRANSFORM_ASYNC_UNLOCK, &unlocked);
        return unlocked && type_ && is(t, MFVideoFormat_NV12) ? S_OK : MF_E_TRANSFORM_TYPE_NOT_SET;
    }
    HRESULT STDMETHODCALLTYPE SetOutputType(DWORD, IMFMediaType *t, DWORD) override {
        if (!is(t, MFVideoFormat_AV1)) return MF_E_INVALIDMEDIATYPE;
        t->AddRef();
        if (type_) type_->Release();
        type_ = t;
        const BYTE head[3] = {0x0a, 0x01, 0x77};
        type_->SetBlob(MF_MT_MPEG_SEQUENCE_HEADER, head, sizeof head);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetInputCurrentType(DWORD, IMFMediaType **) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetOutputCurrentType(DWORD i, IMFMediaType **t) override { return GetOutputAvailableType(0, i, t); }
    HRESULT STDMETHODCALLTYPE GetInputStatus(DWORD, DWORD *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE GetOutputStatus(DWORD *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE SetOutputBounds(LONGLONG, LONGLONG) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE ProcessEvent(DWORD, IMFMediaEvent *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE ProcessMessage(MFT_MESSAGE_TYPE m, ULONG_PTR) override {
        if (m == MFT_MESSAGE_NOTIFY_START_OF_STREAM) say(METransformNeedInput);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE ProcessInput(DWORD, IMFSample *s, DWORD) override {
        IMFMediaBuffer *b = nullptr;
        BYTE *d = nullptr;
        DWORD len = 0;
        LONGLONG at = 0;
        s->GetSampleTime(&at);
        s->ConvertToContiguousBuffer(&b);
        b->Lock(&d, nullptr, &len);
        EnterCriticalSection(&lock_);
        One o = {{0x32, 6, d[0], d[len * 2 / 3], d[len - 1], static_cast<BYTE>(key_), static_cast<BYTE>(bps_ / 100000), static_cast<BYTE>(len / 1000)}, at, key_};
        key_ = false;
        held_[n_++ % 8] = o;
        LeaveCriticalSection(&lock_);
        b->Unlock();
        b->Release();
        if (how_ & kSilent && n_ > 1) return S_OK;
        if (how_ & kChanges && n_ == 2) {
            changing_ = true;
            say(METransformHaveOutput);
        }
        if (!(how_ & kLate) || n_ > 1) say(METransformHaveOutput);
        say(METransformNeedInput);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE ProcessOutput(DWORD, DWORD, MFT_OUTPUT_DATA_BUFFER *o, DWORD *) override {
        if (changing_) {
            changing_ = false;
            return MF_E_TRANSFORM_STREAM_CHANGE;
        }
        EnterCriticalSection(&lock_);
        const One one = held_[taken_++ % 8];
        LeaveCriticalSection(&lock_);
        IMFMediaBuffer *b = nullptr;
        if (how_ & kOwnSamples) {
            if (!o->pSample) return E_INVALIDARG;
            o->pSample->GetBufferByIndex(0, &b);
        } else {
            find<decltype(&MFCreateSample)>("MFCreateSample")(&o->pSample);
            find<decltype(&MFCreateMemoryBuffer)>("MFCreateMemoryBuffer")(sizeof one.data, &b);
            o->pSample->AddBuffer(b);
        }
        BYTE *d = nullptr;
        b->Lock(&d, nullptr, nullptr);
        std::memcpy(d, one.data, sizeof one.data);
        b->Unlock();
        b->SetCurrentLength(sizeof one.data);
        b->Release();
        o->pSample->SetSampleTime(one.at);
        o->pSample->SetUINT32(MFSampleExtension_CleanPoint, one.key);
        return S_OK;
    }

private:
    struct One {
        BYTE data[8];
        LONGLONG at;
        bool key;
    };
    ~Pretend() = default;
    void say(MediaEventType t) { events_->QueueEventParamVar(t, GUID{}, S_OK, nullptr); }
    static bool is(IMFMediaType *t, const GUID &want) {
        GUID g = {};
        return SUCCEEDED(t->GetGUID(MF_MT_SUBTYPE, &g)) && g == want;
    }
    int how_;
    volatile LONG refs_ = 1;
    CRITICAL_SECTION lock_;
    IMFMediaEventQueue *events_ = nullptr;
    IMFAttributes *about_ = nullptr;
    IMFMediaType *type_ = nullptr;
    One held_[8] = {};
    unsigned n_ = 0, taken_ = 0;
    ULONG bps_ = 0;
    bool key_ = false, changing_ = false;
};

} // namespace

extern "C" {
IUnknown *ll_pretend_encoder(int how) {
    void *p = std::malloc(sizeof(Pretend));
    return p ? static_cast<IMFTransform *>(::new (p) Pretend(how)) : nullptr;
}
void ll_pretend_release(IUnknown *p) { p->Release(); }
int ll_pretend_alive() { return alive; }
}
