// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// Lantern Link's sound in and out, through PipeWire. Adapted from Lantern
// Audio's cpp/pw_link_audio.cpp.
//
// - A capture reads sound to send, as 16-bit stereo at 48 kHz, so it can be
//   cut into Link's 5 ms blocks: everything you hear (the default output's
//   monitor), a microphone, or one of Lantern Audio's mixes.
// - An "apps" sink is a sound device on this PC, "Lantern Link: to <PC>".
//   Apps pointed at it are sent to that PC, and nothing else is.
// - A "from" source is a microphone-like device on this PC, "Lantern Link:
//   from <PC>", which plays what that PC sends, so OBS or a voice app can
//   record it.
// - The device list says which microphones there are, and whether Lantern
//   Audio's mixes are there.
//
// Each stream keeps a short store of samples (at most half a second; older
// sound is dropped and counted). Nothing here touches the network.
//
// PipeWire is opened at run time; without its headers at build time the
// functions below do nothing, and the app still runs (with no sound).

#include <cstddef>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <string>
#include <vector>

extern "C" {
void *ll_capture_new(const char *target, int capture_sink);
void *ll_sink_new(const char *node_name, const char *description);
void *ll_source_new(const char *node_name, const char *description);
std::size_t ll_take(void *handle, std::int16_t *out, std::size_t samples);
void ll_push(void *handle, const std::int16_t *samples, std::size_t count);
std::size_t ll_queued(void *handle);
int ll_alive(void *handle);
std::uint64_t ll_dropped(void *handle);
void ll_free(void *handle);
char *ll_list_devices(void);
void ll_free_text(char *text);
int ll_sound_works(void);
}

#ifndef LANTERN_HAVE_PIPEWIRE

void *ll_capture_new(const char *, int) { return nullptr; }
void *ll_sink_new(const char *, const char *) { return nullptr; }
void *ll_source_new(const char *, const char *) { return nullptr; }
std::size_t ll_take(void *, std::int16_t *, std::size_t) { return 0; }
void ll_push(void *, const std::int16_t *, std::size_t) {}
std::size_t ll_queued(void *) { return 0; }
int ll_alive(void *) { return 0; }
std::uint64_t ll_dropped(void *) { return 0; }
void ll_free(void *) {}
char *ll_list_devices(void) { return nullptr; }
void ll_free_text(char *) {}
int ll_sound_works(void) { return 0; }

#else

#include <atomic>

#include "pw_api.h"

namespace {

using lantern_pw::api;

constexpr std::uint32_t kRate = 48000;
constexpr std::uint32_t kChannels = 2;
// Half a second of stereo samples.
constexpr std::size_t kMax = kRate * kChannels / 2;
// The most sound waiting to be played: 150 ms.
constexpr std::size_t kKeepPlaying = kRate * kChannels * 15 / 100;

// A first-in, first-out store of samples. The streams don't ask for a
// real-time thread, so the PipeWire side runs on its own loop thread and a
// mutex is fine.
struct Store {
    std::mutex m;
    std::vector<std::int16_t> buf = std::vector<std::int16_t>(kMax);
    std::size_t head = 0;
    std::size_t len = 0;
    std::uint64_t dropped = 0;

    void put(const std::int16_t *s, std::size_t n) {
        std::lock_guard<std::mutex> g(m);
        for (std::size_t i = 0; i < n; i++) {
            if (len == kMax) {
                // Full: drop the oldest sample so the newest sound wins.
                head = (head + 1) % kMax;
                len--;
                dropped++;
            }
            buf[(head + len) % kMax] = s[i];
            len++;
        }
    }
    // Take exactly n samples, or nothing if fewer are there.
    bool take(std::int16_t *out, std::size_t n) {
        std::lock_guard<std::mutex> g(m);
        if (n == 0 || len < n) return false;
        for (std::size_t i = 0; i < n; i++) out[i] = buf[(head + i) % kMax];
        head = (head + n) % kMax;
        len -= n;
        return true;
    }
    std::size_t take_some(std::int16_t *out, std::size_t n) {
        std::lock_guard<std::mutex> g(m);
        std::size_t k = n < len ? n : len;
        for (std::size_t i = 0; i < k; i++) out[i] = buf[(head + i) % kMax];
        head = (head + k) % kMax;
        len -= k;
        return k;
    }
    // Keep only the newest `keep` samples (whole frames).
    void trim(std::size_t keep) {
        std::lock_guard<std::mutex> g(m);
        if (len <= keep) return;
        std::size_t drop = len - keep;
        drop -= drop % kChannels;
        head = (head + drop) % kMax;
        len -= drop;
        dropped += drop;
    }
    std::size_t size() {
        std::lock_guard<std::mutex> g(m);
        return len;
    }
};

struct Stream {
    pw_thread_loop *loop = nullptr;
    pw_stream *stream = nullptr;
    Store store;
    std::atomic<bool> dead{false};
};

const spa_pod *s16_stereo(spa_pod_builder *b) {
    spa_audio_info_raw info{};
    info.format = SPA_AUDIO_FORMAT_S16;
    info.rate = kRate;
    info.channels = kChannels;
    info.position[0] = SPA_AUDIO_CHANNEL_FL;
    info.position[1] = SPA_AUDIO_CHANNEL_FR;
    return spa_format_audio_raw_build(b, SPA_PARAM_EnumFormat, &info);
}

void on_state(void *data, pw_stream_state, pw_stream_state state, const char *) {
    Stream *s = static_cast<Stream *>(data);
    if (state == PW_STREAM_STATE_ERROR || state == PW_STREAM_STATE_UNCONNECTED) s->dead.store(true);
}

void in_process(void *data) {
    Stream *s = static_cast<Stream *>(data);
    pw_buffer *b = api().dequeue(s->stream);
    if (!b) return;
    spa_buffer *buf = b->buffer;
    if (buf->n_datas > 0 && buf->datas[0].data && buf->datas[0].chunk) {
        const spa_chunk *c = buf->datas[0].chunk;
        std::uint32_t max = buf->datas[0].maxsize;
        std::uint32_t off = c->offset < max ? c->offset : max;
        std::uint32_t size = c->size <= max - off ? c->size : max - off;
        const auto *p = reinterpret_cast<const std::int16_t *>(static_cast<const std::uint8_t *>(buf->datas[0].data) + off);
        // Whole frames only.
        std::size_t n = (size / (sizeof(std::int16_t) * kChannels)) * kChannels;
        s->store.put(p, n);
    }
    api().queue(s->stream, b);
}

void out_process(void *data) {
    Stream *s = static_cast<Stream *>(data);
    pw_buffer *b = api().dequeue(s->stream);
    if (!b) return;
    spa_buffer *buf = b->buffer;
    if (buf->n_datas > 0 && buf->datas[0].data && buf->datas[0].chunk) {
        std::uint32_t stride = sizeof(std::int16_t) * kChannels;
        std::uint32_t frames = buf->datas[0].maxsize / stride;
        if (b->requested > 0 && b->requested < frames) frames = static_cast<std::uint32_t>(b->requested);
        auto *out = static_cast<std::int16_t *>(buf->datas[0].data);
        std::size_t want = static_cast<std::size_t>(frames) * kChannels;
        std::size_t got = s->store.take_some(out, want);
        // Silence where sound hasn't arrived yet.
        if (got < want) std::memset(out + got, 0, (want - got) * sizeof(std::int16_t));
        buf->datas[0].chunk->offset = 0;
        buf->datas[0].chunk->stride = static_cast<std::int32_t>(stride);
        buf->datas[0].chunk->size = frames * stride;
    }
    api().queue(s->stream, b);
}

const pw_stream_events &in_events() {
    static pw_stream_events e = [] {
        pw_stream_events x{};
        x.version = PW_VERSION_STREAM_EVENTS;
        x.state_changed = on_state;
        x.process = in_process;
        return x;
    }();
    return e;
}

const pw_stream_events &out_events() {
    static pw_stream_events e = [] {
        pw_stream_events x{};
        x.version = PW_VERSION_STREAM_EVENTS;
        x.state_changed = on_state;
        x.process = out_process;
        return x;
    }();
    return e;
}

void free_stream(Stream *s) {
    if (!s) return;
    auto &a = api();
    if (s->loop) {
        a.lock(s->loop);
        if (s->stream) a.stream_destroy(s->stream);
        s->stream = nullptr;
        a.unlock(s->loop);
        a.loop_stop(s->loop);
        a.loop_destroy(s->loop);
    }
    delete s;
}

// Start a stream on its own loop thread, or give back nullptr.
Stream *open_stream(pw_properties *props, const pw_stream_events &events, pw_direction dir, pw_stream_flags flags) {
    auto &a = api();
    if (!props) return nullptr;
    Stream *s = new Stream;
    s->loop = a.loop_new("lantern-link-sound", nullptr);
    if (!s->loop || a.loop_start(s->loop) < 0) {
        // (props leaks here; only when PipeWire itself fails to start.)
        if (s->loop) a.loop_destroy(s->loop);
        s->loop = nullptr;
        delete s;
        return nullptr;
    }
    a.lock(s->loop);
    s->stream = a.stream_new(a.get_loop(s->loop), "lantern-link", props, &events, s);
    bool ok = s->stream != nullptr;
    if (ok) {
        std::uint8_t mem[1024];
        spa_pod_builder b = SPA_POD_BUILDER_INIT(mem, sizeof mem);
        const spa_pod *params[1] = {s16_stereo(&b)};
        ok = a.stream_connect(s->stream, dir, PW_ID_ANY, flags, params, 1) >= 0;
    }
    a.unlock(s->loop);
    if (!ok) {
        free_stream(s);
        return nullptr;
    }
    return s;
}

// ---- The device list ------------------------------------------------------

struct Lister {
    pw_thread_loop *loop = nullptr;
    std::string text;
    int sync_seq = -1;
    bool done = false;
};

// Keep a list line free of tabs and new lines, so the Rust side can split it.
std::string clean(const char *s) {
    std::string out;
    if (!s) return out;
    for (const char *p = s; *p && out.size() < 200; p++) {
        unsigned char c = static_cast<unsigned char>(*p);
        out.push_back(c < 0x20 || c == 0x7f ? ' ' : static_cast<char>(c));
    }
    return out;
}

void on_global(void *data, uint32_t, uint32_t, const char *type, uint32_t, const spa_dict *props) {
    Lister *l = static_cast<Lister *>(data);
    if (!type || !props || std::strcmp(type, PW_TYPE_INTERFACE_Node) != 0) return;
    const char *cls = spa_dict_lookup(props, PW_KEY_MEDIA_CLASS);
    const char *name = spa_dict_lookup(props, PW_KEY_NODE_NAME);
    if (!cls || !name) return;
    if (std::strcmp(cls, "Audio/Source") != 0 && std::strcmp(cls, "Audio/Sink") != 0 && std::strcmp(cls, "Audio/Source/Virtual") != 0) return;
    const char *desc = spa_dict_lookup(props, PW_KEY_NODE_DESCRIPTION);
    if (!desc) desc = spa_dict_lookup(props, PW_KEY_NODE_NICK);
    l->text += clean(cls) + "\t" + clean(name) + "\t" + clean(desc ? desc : name) + "\n";
}

void on_core_done(void *data, uint32_t id, int seq) {
    Lister *l = static_cast<Lister *>(data);
    if (id == PW_ID_CORE && seq == l->sync_seq) {
        l->done = true;
        api().signal(l->loop, false);
    }
}

void on_core_error(void *data, uint32_t, int, int, const char *) {
    Lister *l = static_cast<Lister *>(data);
    l->done = true;
    api().signal(l->loop, false);
}

} // namespace

// target "" means the default output (with capture_sink) or the default
// microphone.
void *ll_capture_new(const char *target, int capture_sink) {
    auto &a = api();
    if (!a.ok) return nullptr;
    pw_properties *props = a.props_new(
        PW_KEY_MEDIA_TYPE, "Audio",
        PW_KEY_MEDIA_CATEGORY, "Capture",
        PW_KEY_MEDIA_ROLE, "Production",
        PW_KEY_STREAM_CAPTURE_SINK, capture_sink ? "true" : "false",
        PW_KEY_APP_NAME, "Lantern Link",
        PW_KEY_NODE_NAME, "lantern_link.send",
        PW_KEY_NODE_DESCRIPTION, "Lantern Link (sending)",
        PW_KEY_NODE_LATENCY, "240/48000",
        nullptr);
    if (props && target && *target) {
        // A chosen device: stay on it, don't wander to another.
        a.props_set(props, PW_KEY_TARGET_OBJECT, target);
        // PipeWire before 0.3.64 only reads the older name.
        a.props_set(props, "node.target", target);
        a.props_set(props, PW_KEY_NODE_DONT_RECONNECT, "true");
    }
    auto flags = static_cast<pw_stream_flags>(PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS);
    return open_stream(props, in_events(), PW_DIRECTION_INPUT, flags);
}

void *ll_sink_new(const char *node_name, const char *description) {
    auto &a = api();
    if (!a.ok || !node_name || !*node_name) return nullptr;
    pw_properties *props = a.props_new(
        PW_KEY_MEDIA_TYPE, "Audio",
        PW_KEY_MEDIA_CLASS, "Audio/Sink",
        PW_KEY_APP_NAME, "Lantern Link",
        PW_KEY_NODE_NAME, node_name,
        PW_KEY_NODE_DESCRIPTION, description && *description ? description : "Lantern Link",
        PW_KEY_NODE_LATENCY, "240/48000",
        nullptr);
    auto flags = static_cast<pw_stream_flags>(PW_STREAM_FLAG_MAP_BUFFERS);
    return open_stream(props, in_events(), PW_DIRECTION_INPUT, flags);
}

void *ll_source_new(const char *node_name, const char *description) {
    auto &a = api();
    if (!a.ok || !node_name || !*node_name) return nullptr;
    pw_properties *props = a.props_new(
        PW_KEY_MEDIA_TYPE, "Audio",
        PW_KEY_MEDIA_CLASS, "Audio/Source",
        PW_KEY_APP_NAME, "Lantern Link",
        PW_KEY_NODE_NAME, node_name,
        PW_KEY_NODE_DESCRIPTION, description && *description ? description : "Lantern Link",
        PW_KEY_NODE_LATENCY, "240/48000",
        nullptr);
    auto flags = static_cast<pw_stream_flags>(PW_STREAM_FLAG_MAP_BUFFERS);
    return open_stream(props, out_events(), PW_DIRECTION_OUTPUT, flags);
}

std::size_t ll_take(void *handle, std::int16_t *out, std::size_t samples) {
    Stream *s = static_cast<Stream *>(handle);
    if (!s || !out) return 0;
    return s->store.take(out, samples) ? samples : 0;
}

void ll_push(void *handle, const std::int16_t *samples, std::size_t count) {
    Stream *s = static_cast<Stream *>(handle);
    if (!s || !samples) return;
    s->store.put(samples, count - count % kChannels);
    // Sound that piles up (after a hold-up) would stay late for good, so
    // only the newest 150 ms are kept.
    s->store.trim(kKeepPlaying);
}

std::size_t ll_queued(void *handle) {
    Stream *s = static_cast<Stream *>(handle);
    return s ? s->store.size() : 0;
}

int ll_alive(void *handle) {
    Stream *s = static_cast<Stream *>(handle);
    return s && !s->dead.load() ? 1 : 0;
}

std::uint64_t ll_dropped(void *handle) {
    Stream *s = static_cast<Stream *>(handle);
    if (!s) return 0;
    std::lock_guard<std::mutex> g(s->store.m);
    return s->store.dropped;
}

void ll_free(void *handle) { free_stream(static_cast<Stream *>(handle)); }

// One line per sound device: class, node name, description, separated by
// tabs. nullptr when PipeWire can't be asked.
char *ll_list_devices(void) {
    auto &a = api();
    if (!a.ok) return nullptr;
    Lister l;
    l.loop = a.loop_new("lantern-link-devices", nullptr);
    if (!l.loop) return nullptr;
    pw_context *ctx = a.context_new(a.get_loop(l.loop), nullptr, 0);
    if (!ctx || a.loop_start(l.loop) < 0) {
        if (ctx) a.context_destroy(ctx);
        a.loop_destroy(l.loop);
        return nullptr;
    }
    a.lock(l.loop);
    pw_core *core = a.context_connect(ctx, nullptr, 0);
    pw_registry *reg = nullptr;
    spa_hook core_hook{}, reg_hook{};
    pw_core_events core_ev{};
    core_ev.version = PW_VERSION_CORE_EVENTS;
    core_ev.done = on_core_done;
    core_ev.error = on_core_error;
    pw_registry_events reg_ev{};
    reg_ev.version = PW_VERSION_REGISTRY_EVENTS;
    reg_ev.global = on_global;
    bool ok = false;
    if (core) {
        pw_core_add_listener(core, &core_hook, &core_ev, &l);
        reg = pw_core_get_registry(core, PW_VERSION_REGISTRY, 0);
        if (reg) {
            pw_registry_add_listener(reg, &reg_hook, &reg_ev, &l);
            l.sync_seq = pw_core_sync(core, PW_ID_CORE, 0);
            // At most a second: a stuck PipeWire never holds up Link.
            while (!l.done) {
                if (a.timed_wait(l.loop, 1) != 0) break;
            }
            ok = l.done;
            spa_hook_remove(&reg_hook);
            a.proxy_destroy(reinterpret_cast<pw_proxy *>(reg));
        }
        spa_hook_remove(&core_hook);
        a.core_disconnect(core);
    }
    a.unlock(l.loop);
    a.loop_stop(l.loop);
    a.context_destroy(ctx);
    a.loop_destroy(l.loop);
    if (!ok) return nullptr;
    char *out = static_cast<char *>(std::malloc(l.text.size() + 1));
    if (!out) return nullptr;
    std::memcpy(out, l.text.c_str(), l.text.size() + 1);
    return out;
}

void ll_free_text(char *text) { std::free(text); }

int ll_sound_works(void) { return api().ok ? 1 : 0; }

#endif
