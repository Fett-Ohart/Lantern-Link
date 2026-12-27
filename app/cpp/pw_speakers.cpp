// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// Plays a paired PC's sound on this PC's own speakers or headphones, through
// PipeWire: wherever its sound settings send it, which is the default output
// until someone moves it there. How the sound is kept even is adapted from
// Lantern Audio's cpp/pw_player.cpp.
//
// "Everything you hear" leaves this sound out (`Watch::mirror` in
// cpp/pw_watch.h knows it by its name, which starts with "lantern_link."), so
// it never goes back to the PC it came from.

#include <cstddef>
#include <cstdint>

extern "C" {
void *ll_speakers_new(const char *node_name, const char *description);
void ll_speakers_push(void *handle, const std::int16_t *samples, std::size_t count);
int ll_speakers_alive(void *handle);
void ll_speakers_free(void *handle);
// For the tests: one that plays nowhere, and the sound it would play.
void *ll_speakers_offline(void);
void ll_speakers_render(void *handle, std::int16_t *out, std::size_t frames);
}

#ifndef LANTERN_HAVE_PIPEWIRE

void *ll_speakers_new(const char *, const char *) { return nullptr; }
void ll_speakers_push(void *, const std::int16_t *, std::size_t) {}
int ll_speakers_alive(void *) { return 0; }
void ll_speakers_free(void *) {}
void *ll_speakers_offline(void) { return nullptr; }
void ll_speakers_render(void *, std::int16_t *, std::size_t) {}

#else

#include <algorithm>
#include <atomic>
#include <deque>
#include <mutex>

#include "pw_api.h"

namespace {

using lantern_pw::api;

constexpr std::uint32_t kRate = 48000;
constexpr std::uint32_t kChannels = 2;
// Coming in takes 10 ms, so there's no click.
constexpr float kFadeStep = 1.0f / (kRate / 100);

struct Speakers {
    pw_thread_loop *loop = nullptr;
    pw_stream *stream = nullptr;
    std::atomic<bool> dead{false};
    std::mutex m;
    std::deque<std::int16_t> feed;
    bool flowing = false;
    float last[kChannels] = {0.0f, 0.0f};
    float gain = 0.0f;
    // More waits after the sound ran dry; and the least that waited lately.
    std::size_t extra = 0;
    std::size_t least = SIZE_MAX;
    std::size_t calm = 0;
    int looks = 0, nudge = 0;

    void drop_frames(std::size_t n) { feed.erase(feed.begin(), feed.begin() + static_cast<std::ptrdiff_t>(n * kChannels)); }

    // A little waits at all times, so the sound plays evenly; and the two
    // PCs' clocks never run quite alike, so now and then one step is left out
    // or played twice to stay near that amount.
    void fill(std::int16_t *out, std::uint32_t frames) {
        std::lock_guard<std::mutex> g(m);
        const std::size_t aim = frames + kRate / 100 + extra;
        const std::size_t low = kRate / 200;
        std::size_t have = feed.size() / kChannels;
        if (have > aim * 3) {
            drop_frames(have - aim);
            have = aim;
            gain = 0.0f;
        }
        if (!flowing && have >= aim) {
            flowing = true;
            gain = 0.0f;
        }
        // What's left after this turn.
        if (flowing) least = std::min(least, have > frames ? have - frames : 0);
        if (++looks >= 25) {
            nudge = least < low ? -1 : least != SIZE_MAX && least > low + extra + kRate / 100 ? 1 : 0;
            least = SIZE_MAX;
            looks = 0;
        }
        // Even for a minute: a little less has to wait again.
        calm = flowing ? calm + frames : 0;
        if (calm >= std::size_t(kRate) * 60) {
            calm = 0;
            extra -= std::min<std::size_t>(extra, kRate / 100);
        }
        for (std::uint32_t i = 0; i < frames; i++) {
            if (flowing && feed.size() < kChannels) {
                flowing = false;
                extra = std::min<std::size_t>(extra + kRate / 100, kRate / 20);
            }
            if (!flowing) {
                // Ran dry: down to silence softly, without a click.
                for (std::uint32_t c = 0; c < kChannels; c++) out[i * kChannels + c] = static_cast<std::int16_t>(last[c] *= 0.98f);
                continue;
            }
            if (gain < 1.0f) gain = std::min(1.0f, gain + kFadeStep);
            for (std::uint32_t c = 0; c < kChannels; c++) {
                last[c] = static_cast<float>(feed[c]) * gain;
                out[i * kChannels + c] = static_cast<std::int16_t>(last[c]);
            }
            if (nudge < 0 && i % 480 == 120) continue;
            drop_frames(1);
            if (nudge > 0 && i % 480 == 120 && feed.size() >= kChannels) drop_frames(1);
        }
    }
};

void on_state(void *data, pw_stream_state, pw_stream_state state, const char *) {
    if (state == PW_STREAM_STATE_ERROR || state == PW_STREAM_STATE_UNCONNECTED) static_cast<Speakers *>(data)->dead.store(true);
}

void on_process(void *data) {
    auto *s = static_cast<Speakers *>(data);
    pw_buffer *b = api().dequeue(s->stream);
    if (!b) return;
    spa_buffer *buf = b->buffer;
    if (buf->n_datas > 0 && buf->datas[0].data && buf->datas[0].chunk) {
        const std::uint32_t stride = sizeof(std::int16_t) * kChannels;
        std::uint32_t frames = buf->datas[0].maxsize / stride;
        if (b->requested > 0 && b->requested < frames) frames = static_cast<std::uint32_t>(b->requested);
        s->fill(static_cast<std::int16_t *>(buf->datas[0].data), frames);
        buf->datas[0].chunk->offset = 0;
        buf->datas[0].chunk->stride = static_cast<std::int32_t>(stride);
        buf->datas[0].chunk->size = frames * stride;
    }
    api().queue(s->stream, b);
}

const pw_stream_events &events() {
    static pw_stream_events e = [] {
        pw_stream_events x{};
        x.version = PW_VERSION_STREAM_EVENTS;
        x.state_changed = on_state;
        x.process = on_process;
        return x;
    }();
    return e;
}

} // namespace

void *ll_speakers_new(const char *node_name, const char *description) {
    auto &a = api();
    if (!a.ok || !node_name || !*node_name) return nullptr;
    pw_properties *props = a.props_new(
        PW_KEY_MEDIA_TYPE, "Audio",
        PW_KEY_MEDIA_CATEGORY, "Playback",
        PW_KEY_MEDIA_ROLE, "Music",
        // Its own place in what sound settings remember (see ll_capture_new).
        PW_KEY_APP_ID, "lantern-link.speakers",
        PW_KEY_APP_NAME, "Lantern Link",
        PW_KEY_NODE_NAME, node_name,
        PW_KEY_NODE_DESCRIPTION, description && *description ? description : "Lantern Link",
        PW_KEY_MEDIA_NAME, description && *description ? description : "Lantern Link",
        // The same size as the capture asks for (kPiece in pw_link_sound.cpp).
        PW_KEY_NODE_LATENCY, "1024/48000",
        nullptr);
    if (!props) return nullptr;
    auto *s = new Speakers;
    s->loop = a.loop_new("lantern-link-play", nullptr);
    if (!s->loop || a.loop_start(s->loop) < 0) {
        if (s->loop) a.loop_destroy(s->loop);
        delete s;
        return nullptr;
    }
    a.lock(s->loop);
    s->stream = a.stream_new(a.get_loop(s->loop), "lantern-link", props, &events(), s);
    bool ok = s->stream != nullptr;
    if (ok) {
        std::uint8_t mem[1024];
        spa_pod_builder b = SPA_POD_BUILDER_INIT(mem, sizeof mem);
        spa_audio_info_raw info{};
        info.format = SPA_AUDIO_FORMAT_S16;
        info.rate = kRate;
        info.channels = kChannels;
        info.position[0] = SPA_AUDIO_CHANNEL_FL;
        info.position[1] = SPA_AUDIO_CHANNEL_FR;
        const spa_pod *params[1] = {spa_format_audio_raw_build(&b, SPA_PARAM_EnumFormat, &info)};
        const auto flags = static_cast<pw_stream_flags>(PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS);
        ok = a.stream_connect(s->stream, PW_DIRECTION_OUTPUT, PW_ID_ANY, flags, params, 1) >= 0;
    }
    a.unlock(s->loop);
    if (!ok) {
        ll_speakers_free(s);
        return nullptr;
    }
    return s;
}

void ll_speakers_push(void *handle, const std::int16_t *samples, std::size_t count) {
    auto *s = static_cast<Speakers *>(handle);
    if (!s || !samples) return;
    std::lock_guard<std::mutex> g(s->m);
    // Half a second at most (nothing takes it while there are no speakers).
    if (s->feed.size() > kRate) s->feed.clear();
    s->feed.insert(s->feed.end(), samples, samples + (count - count % kChannels));
}

int ll_speakers_alive(void *handle) {
    auto *s = static_cast<Speakers *>(handle);
    return s && !s->dead.load() ? 1 : 0;
}

void ll_speakers_free(void *handle) {
    auto *s = static_cast<Speakers *>(handle);
    if (!s) return;
    auto &a = api();
    if (s->loop) {
        // Disconnected first, freed once the loop has stopped (see
        // free_stream in pw_link_sound.cpp).
        a.lock(s->loop);
        if (s->stream) a.stream_disconnect(s->stream);
        a.unlock(s->loop);
        a.loop_stop(s->loop);
        if (s->stream) a.stream_destroy(s->stream);
        a.loop_destroy(s->loop);
    }
    delete s;
}

void *ll_speakers_offline(void) { return new Speakers; }

void ll_speakers_render(void *handle, std::int16_t *out, std::size_t frames) {
    auto *s = static_cast<Speakers *>(handle);
    if (s && out) s->fill(out, static_cast<std::uint32_t>(frames));
}

#endif
