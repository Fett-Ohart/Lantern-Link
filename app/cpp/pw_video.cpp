// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// Video through PipeWire:
//
// - A capture takes pictures of a screen or window the person picked in the
//   desktop's own dialog (cpp/portal.cpp asks for it and gives the
//   connection). Only the newest picture is kept, and none is given on
//   before PipeWire says it comes from what was picked and nothing else:
//   the session manager joins the two, and could join something else (a
//   webcam, say) when what was picked has just gone. Then it ends.
// - A camera is a device on this PC, "Lantern Link: video from <PC>", which
//   shows what that PC sends, so OBS can pick it like a webcam.
//
// Nothing here touches the network. Without PipeWire's headers at build
// time the functions do nothing.

#include <cstddef>
#include <cstdint>

extern "C" {
void ll_vcap_active(void *handle, int on);
void *ll_vcap_new(int fd, std::uint32_t node);
int ll_vcap_wait(void *handle, std::uint64_t *n, int ms, std::uint32_t *w, std::uint32_t *h, std::uint32_t *stride, int *red_first);
std::size_t ll_vcap_copy(void *handle, std::uint8_t *out, std::size_t room);
void ll_vcap_free(void *handle);
void *ll_vcam_new(const char *node_name, const char *description, std::uint32_t w, std::uint32_t h);
int ll_vcam_watched(void *handle);
int ll_vcam_alive(void *handle);
void ll_vcam_push(void *handle, const std::uint8_t *pixels, std::size_t size);
void ll_vcam_free(void *handle);
}

#ifndef LANTERN_HAVE_PIPEWIRE

#include <unistd.h>
void ll_vcap_active(void *, int) {}
void *ll_vcap_new(int fd, std::uint32_t) { if (fd >= 0) ::close(fd); return nullptr; }
int ll_vcap_wait(void *, std::uint64_t *, int, std::uint32_t *, std::uint32_t *, std::uint32_t *, int *) { return -1; }
std::size_t ll_vcap_copy(void *, std::uint8_t *, std::size_t) { return 0; }
void ll_vcap_free(void *) {}
void *ll_vcam_new(const char *, const char *, std::uint32_t, std::uint32_t) { return nullptr; }
int ll_vcam_watched(void *) { return 0; }
int ll_vcam_alive(void *) { return 0; }
void ll_vcam_push(void *, const std::uint8_t *, std::size_t) {}
void ll_vcam_free(void *) {}

#else

#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstring>
#include <mutex>
#include <unistd.h>
#include <vector>

#include "pw_api.h"
#include "pw_watch.h"
#include <spa/param/buffers.h>
#include <spa/param/video/format-utils.h>
#include <spa/pod/dynamic.h>

namespace {

using lantern_pw::api;

constexpr std::uint32_t kMaxSide = 16384;

struct Video {
    pw_thread_loop *loop = nullptr;
    pw_context *context = nullptr;
    pw_core *core = nullptr;
    pw_stream *stream = nullptr;
    spa_hook hook{};
    // Capture: where its pictures come from. (The desktop's own connection
    // shows only what was shared.)
    bool looks = false;
    lantern_pw::Watch watch;
    std::atomic<bool> right{false}; // fed by what was picked, by nothing else
    std::atomic<bool> dead{false};
    std::atomic<bool> streaming{false};

    // Set by the format; only used on the loop's thread.
    spa_video_info_raw format{};

    std::mutex m;
    std::condition_variable fresh;
    // Capture: the newest picture. Camera: the one being shown.
    std::vector<std::uint8_t> data;
    std::uint32_t w = 0, h = 0, stride = 0;
    bool red_first = false;
    std::uint64_t n = 0;
    bool active = true;  // only the reader's thread asks
};

// Look again at where a capture's pictures come from.
void look(Video *v) {
    auto &w = v->watch;
    w.me = v->stream ? api().stream_node(v->stream) : PW_ID_ANY;
    const bool known = w.me != PW_ID_ANY && w.synced;
    bool any = false;
    const auto fit = known ? w.all(any) : lantern_pw::Watch::Unsure;
    v->right.store(fit == lantern_pw::Watch::Yes && any);
    // Something else feeds it, or what was picked has gone (its number may
    // be another's soon).
    if (fit == lantern_pw::Watch::No || (known && !w.there())) v->dead.store(true);
    if (v->dead.load()) {
        std::lock_guard<std::mutex> g(v->m);
        v->data.clear();
    }
    v->fresh.notify_all();
}

void on_state(void *data, pw_stream_state, pw_stream_state state, const char *) {
    auto *v = static_cast<Video *>(data);
    v->streaming.store(state == PW_STREAM_STATE_STREAMING);
    if (v->looks) look(v);
    if (state == PW_STREAM_STATE_ERROR || state == PW_STREAM_STATE_UNCONNECTED) {
        v->dead.store(true);
        v->fresh.notify_all();
    }
}

// Ask for plain memory: pictures that stay on the graphics card can't be
// read here.
void ask_for_memory(Video *v, std::uint32_t size, std::uint32_t stride) {
    std::uint8_t mem[1024];
    spa_pod_builder b = SPA_POD_BUILDER_INIT(mem, sizeof mem);
    const spa_pod *params[2];
    std::uint32_t n = 0;
    const int kinds = (1 << SPA_DATA_MemPtr) | (1 << SPA_DATA_MemFd);
    if (size) {
        params[n++] = static_cast<const spa_pod *>(spa_pod_builder_add_object(&b,
            SPA_TYPE_OBJECT_ParamBuffers, SPA_PARAM_Buffers,
            SPA_PARAM_BUFFERS_buffers, SPA_POD_CHOICE_RANGE_Int(4, 2, 8),
            SPA_PARAM_BUFFERS_blocks, SPA_POD_Int(1),
            SPA_PARAM_BUFFERS_size, SPA_POD_Int(static_cast<int>(size)),
            SPA_PARAM_BUFFERS_stride, SPA_POD_Int(static_cast<int>(stride)),
            SPA_PARAM_BUFFERS_dataType, SPA_POD_CHOICE_FLAGS_Int(kinds)));
    } else {
        params[n++] = static_cast<const spa_pod *>(spa_pod_builder_add_object(&b,
            SPA_TYPE_OBJECT_ParamBuffers, SPA_PARAM_Buffers,
            SPA_PARAM_BUFFERS_buffers, SPA_POD_CHOICE_RANGE_Int(4, 2, 8),
            SPA_PARAM_BUFFERS_dataType, SPA_POD_CHOICE_FLAGS_Int(kinds)));
        // A window's picture can be smaller than its buffer.
        params[n++] = static_cast<const spa_pod *>(spa_pod_builder_add_object(&b,
            SPA_TYPE_OBJECT_ParamMeta, SPA_PARAM_Meta,
            SPA_PARAM_META_type, SPA_POD_Id(SPA_META_VideoCrop),
            SPA_PARAM_META_size, SPA_POD_Int(static_cast<int>(sizeof(spa_meta_region)))));
    }
    api().stream_params(v->stream, params, n);
}

void on_format(void *data, std::uint32_t id, const spa_pod *param) {
    auto *v = static_cast<Video *>(data);
    if (!param || id != SPA_PARAM_Format) return;
    std::uint32_t type = 0, subtype = 0;
    if (spa_format_parse(param, &type, &subtype) < 0 || type != SPA_MEDIA_TYPE_video || subtype != SPA_MEDIA_SUBTYPE_raw) return;
    spa_video_info_raw f{};
    if (spa_format_video_raw_parse(param, &f) < 0) return;
    if (f.size.width == 0 || f.size.height == 0 || f.size.width > kMaxSide || f.size.height > kMaxSide) return;
    v->format = f;
    ask_for_memory(v, 0, 0);
}

void on_cam_format(void *data, std::uint32_t id, const spa_pod *param) {
    auto *v = static_cast<Video *>(data);
    if (!param || id != SPA_PARAM_Format) return;
    ask_for_memory(v, v->stride * v->h, v->stride);
}

void take_picture(void *data) {
    auto *v = static_cast<Video *>(data);
    // Only the newest picture counts.
    pw_buffer *b = nullptr;
    while (pw_buffer *next = api().dequeue(v->stream)) {
        if (b) api().queue(v->stream, b);
        b = next;
    }
    if (!b) return;
    if (v->dead.load()) {
        api().queue(v->stream, b);
        return;
    }
    spa_buffer *buf = b->buffer;
    const bool ok = buf->n_datas > 0 && buf->datas[0].data && buf->datas[0].chunk && v->format.size.width > 0;
    if (ok && buf->datas[0].chunk->size > 0 && !(buf->datas[0].chunk->flags & SPA_CHUNK_FLAG_CORRUPTED)) {
        const spa_data &d = buf->datas[0];
        std::uint32_t w = v->format.size.width, h = v->format.size.height, x = 0, y = 0;
        const auto *crop = static_cast<const spa_meta_region *>(spa_buffer_find_meta_data(buf, SPA_META_VideoCrop, sizeof(spa_meta_region)));
        if (crop && spa_meta_region_is_valid(crop) && crop->region.position.x >= 0 && crop->region.position.y >= 0
            && static_cast<std::uint32_t>(crop->region.position.x) < w && static_cast<std::uint32_t>(crop->region.position.y) < h) {
            x = static_cast<std::uint32_t>(crop->region.position.x);
            y = static_cast<std::uint32_t>(crop->region.position.y);
            w = crop->region.size.width < w - x ? crop->region.size.width : w - x;
            h = crop->region.size.height < h - y ? crop->region.size.height : h - y;
        }
        const std::size_t stride = d.chunk->stride > 0 ? static_cast<std::size_t>(d.chunk->stride) : static_cast<std::size_t>(v->format.size.width) * 4;
        const std::size_t off = d.chunk->offset;
        const std::size_t row = static_cast<std::size_t>(w) * 4;
        // Never past the end of the buffer, whatever the sizes say.
        const std::size_t last = off + stride * (static_cast<std::size_t>(y) + h - 1) + static_cast<std::size_t>(x) * 4 + row;
        if (w > 0 && h > 0 && stride >= row && last <= d.maxsize) {
            const auto f = v->format.format;
            const auto *src = static_cast<const std::uint8_t *>(d.data) + off + stride * y + static_cast<std::size_t>(x) * 4;
            {
                std::lock_guard<std::mutex> g(v->m);
                v->data.resize(row * h);
                if (stride == row) {
                    std::memcpy(v->data.data(), src, row * h);
                } else {
                    for (std::uint32_t r = 0; r < h; r++) std::memcpy(v->data.data() + row * r, src + stride * r, row);
                }
                v->w = w;
                v->h = h;
                v->stride = static_cast<std::uint32_t>(row);
                v->red_first = f == SPA_VIDEO_FORMAT_RGBx || f == SPA_VIDEO_FORMAT_RGBA;
                v->n++;
            }
            v->fresh.notify_all();
        }
    }
    api().queue(v->stream, b);
}

void give_picture(void *data) {
    auto *v = static_cast<Video *>(data);
    pw_buffer *b = api().dequeue(v->stream);
    if (!b) return;
    spa_buffer *buf = b->buffer;
    if (buf->n_datas > 0 && buf->datas[0].data && buf->datas[0].chunk) {
        std::lock_guard<std::mutex> g(v->m);
        const std::size_t n = v->data.size() < buf->datas[0].maxsize ? v->data.size() : buf->datas[0].maxsize;
        std::memcpy(buf->datas[0].data, v->data.data(), n);
        buf->datas[0].chunk->offset = 0;
        buf->datas[0].chunk->size = static_cast<std::uint32_t>(n);
        buf->datas[0].chunk->stride = static_cast<std::int32_t>(v->stride);
        buf->datas[0].chunk->flags = 0;
    }
    api().queue(v->stream, b);
}

const pw_stream_events &cap_events() {
    static const pw_stream_events e = [] {
        pw_stream_events x{};
        x.version = PW_VERSION_STREAM_EVENTS;
        x.state_changed = on_state;
        x.param_changed = on_format;
        x.process = take_picture;
        return x;
    }();
    return e;
}

const pw_stream_events &cam_events() {
    static const pw_stream_events e = [] {
        pw_stream_events x{};
        x.version = PW_VERSION_STREAM_EVENTS;
        x.state_changed = on_state;
        x.param_changed = on_cam_format;
        x.process = give_picture;
        return x;
    }();
    return e;
}

void free_video(Video *v) {
    if (!v) return;
    auto &a = api();
    if (v->loop) {
        a.lock(v->loop);
        v->watch.stop();
        // In this order: see free_stream in cpp/pw_link_sound.cpp.
        if (v->stream) a.stream_disconnect(v->stream);
        a.unlock(v->loop);
        a.loop_stop(v->loop);
        if (v->stream) a.stream_destroy(v->stream);
        if (v->core) a.core_disconnect(v->core);
        if (v->context) a.context_destroy(v->context);
        a.loop_destroy(v->loop);
    }
    delete v;
}

} // namespace

// Takes over `fd`, PipeWire's connection from the desktop's dialog.
void *ll_vcap_new(int fd, std::uint32_t node) {
    auto &a = api();
    if (!a.ok) {
        ::close(fd);
        return nullptr;
    }
    auto *v = new Video;
    v->loop = a.loop_new("lantern-link-video", nullptr);
    if (v->loop) v->context = a.context_new(a.get_loop(v->loop), nullptr, 0);
    if (!v->context || a.loop_start(v->loop) < 0) {
        ::close(fd);
        if (v->context) a.context_destroy(v->context);
        if (v->loop) a.loop_destroy(v->loop);
        delete v;
        return nullptr;
    }
    a.lock(v->loop);
    // Closes `fd` itself, also when it fails.
    v->core = a.context_connect_fd(v->context, fd, nullptr, 0);
    bool ok = v->core != nullptr;
    if (ok) {
        pw_properties *props = a.props_new(
            PW_KEY_MEDIA_TYPE, "Video",
            PW_KEY_MEDIA_CATEGORY, "Capture",
            PW_KEY_MEDIA_ROLE, "Screen",
            PW_KEY_APP_NAME, "Lantern Link",
            PW_KEY_NODE_NAME, "lantern_link.video",
            // Never start on something else (WirePlumber 0.5 and newer).
            "node.dont-fallback", "true",
            nullptr);
        v->stream = a.stream_new_on(v->core, "lantern-link-video", props);
        ok = v->stream != nullptr;
    }
    if (ok) {
        a.stream_listen(v->stream, &v->hook, &cap_events(), v);
        std::uint8_t mem[1024];
        spa_pod_builder b = SPA_POD_BUILDER_INIT(mem, sizeof mem);
        const spa_rectangle def{1920, 1080}, least{1, 1}, most{kMaxSide, kMaxSide};
        const spa_fraction fdef{60, 1}, fleast{0, 1}, fmost{240, 1};
        const spa_pod *params[1] = {static_cast<const spa_pod *>(spa_pod_builder_add_object(&b,
            SPA_TYPE_OBJECT_Format, SPA_PARAM_EnumFormat,
            SPA_FORMAT_mediaType, SPA_POD_Id(SPA_MEDIA_TYPE_video),
            SPA_FORMAT_mediaSubtype, SPA_POD_Id(SPA_MEDIA_SUBTYPE_raw),
            SPA_FORMAT_VIDEO_format, SPA_POD_CHOICE_ENUM_Id(5, SPA_VIDEO_FORMAT_BGRx, SPA_VIDEO_FORMAT_BGRx, SPA_VIDEO_FORMAT_BGRA, SPA_VIDEO_FORMAT_RGBx, SPA_VIDEO_FORMAT_RGBA),
            SPA_FORMAT_VIDEO_size, SPA_POD_CHOICE_RANGE_Rectangle(&def, &least, &most),
            SPA_FORMAT_VIDEO_framerate, SPA_POD_CHOICE_RANGE_Fraction(&fdef, &fleast, &fmost)))};
        const auto flags = static_cast<pw_stream_flags>(PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS
            // Never moved to something else when what was picked goes away.
            | PW_STREAM_FLAG_DONT_RECONNECT);
        ok = a.stream_connect(v->stream, PW_DIRECTION_INPUT, node, flags, params, 1) >= 0;
    }
    if (ok) {
        v->looks = true;
        v->watch.kind = lantern_pw::Watch::Number;
        v->watch.node = node;
        v->watch.changed = [v] { look(v); };
        // Without a view of the links no picture would ever pass.
        ok = v->watch.start(a.get_loop(v->loop));
    }
    a.unlock(v->loop);
    if (!ok) {
        free_video(v);
        return nullptr;
    }
    return v;
}

// Pause the desktop's pictures while nobody watches, or go on. After a pause
// the desktop starts with a whole picture.
void ll_vcap_active(void *handle, int on) {
    auto *v = static_cast<Video *>(handle);
    if (!v || v->active == (on != 0)) return;
    auto &a = api();
    a.lock(v->loop);
    a.stream_active(v->stream, on != 0);
    a.unlock(v->loop);
    v->active = on != 0;
}

// Wait for a picture newer than number *n: 1 when there is one, 0 when not
// in time, -1 when the source has gone.
int ll_vcap_wait(void *handle, std::uint64_t *n, int ms, std::uint32_t *w, std::uint32_t *h, std::uint32_t *stride, int *red_first) {
    auto *v = static_cast<Video *>(handle);
    if (!v) return -1;
    std::unique_lock<std::mutex> g(v->m);
    // An older gcc's wait_for needs the system clock to stay put; the steady
    // clock doesn't.
    const auto until = std::chrono::steady_clock::now() + std::chrono::milliseconds(ms);
    const auto ready = [&] { return v->n != *n && v->right.load(); };
    v->fresh.wait_until(g, until, [&] { return ready() || v->dead.load(); });
    if (v->dead.load() || !ready()) return v->dead.load() ? -1 : 0;
    *n = v->n;
    *w = v->w;
    *h = v->h;
    *stride = v->stride;
    *red_first = v->red_first ? 1 : 0;
    return 1;
}

// Copy the newest picture out. Gives its size; nothing is copied when there
// isn't room.
std::size_t ll_vcap_copy(void *handle, std::uint8_t *out, std::size_t room) {
    auto *v = static_cast<Video *>(handle);
    if (!v) return 0;
    std::lock_guard<std::mutex> g(v->m);
    // It may have changed since the wait.
    if (v->dead.load() || !v->right.load()) return 0;
    if (v->data.size() <= room) std::memcpy(out, v->data.data(), v->data.size());
    return v->data.size();
}

void ll_vcap_free(void *handle) { free_video(static_cast<Video *>(handle)); }

void *ll_vcam_new(const char *node_name, const char *description, std::uint32_t w, std::uint32_t h) {
    auto &a = api();
    if (!a.ok || !node_name || w == 0 || h == 0 || w > kMaxSide || h > kMaxSide) return nullptr;
    auto *v = new Video;
    v->w = w;
    v->h = h;
    v->stride = w * 4;
    v->data.assign(static_cast<std::size_t>(v->stride) * h, 0);
    v->loop = a.loop_new("lantern-link-camera", nullptr);
    if (!v->loop || a.loop_start(v->loop) < 0) {
        if (v->loop) a.loop_destroy(v->loop);
        delete v;
        return nullptr;
    }
    a.lock(v->loop);
    pw_properties *props = a.props_new(
        PW_KEY_MEDIA_TYPE, "Video",
        PW_KEY_MEDIA_CLASS, "Video/Source",
        PW_KEY_MEDIA_ROLE, "Camera",
        PW_KEY_APP_NAME, "Lantern Link",
        PW_KEY_NODE_NAME, node_name,
        PW_KEY_NODE_DESCRIPTION, description && *description ? description : "Lantern Link",
        nullptr);
    v->stream = a.stream_new(a.get_loop(v->loop), "lantern-link-camera", props, &cam_events(), v);
    bool ok = v->stream != nullptr;
    if (ok) {
        std::uint8_t mem[1024];
        spa_pod_builder b = SPA_POD_BUILDER_INIT(mem, sizeof mem);
        const spa_rectangle size{w, h};
        const spa_fraction fdef{60, 1}, fleast{0, 1}, fmost{240, 1};
        const spa_pod *params[1] = {static_cast<const spa_pod *>(spa_pod_builder_add_object(&b,
            SPA_TYPE_OBJECT_Format, SPA_PARAM_EnumFormat,
            SPA_FORMAT_mediaType, SPA_POD_Id(SPA_MEDIA_TYPE_video),
            SPA_FORMAT_mediaSubtype, SPA_POD_Id(SPA_MEDIA_SUBTYPE_raw),
            SPA_FORMAT_VIDEO_format, SPA_POD_Id(SPA_VIDEO_FORMAT_BGRx),
            SPA_FORMAT_VIDEO_size, SPA_POD_Rectangle(&size),
            SPA_FORMAT_VIDEO_framerate, SPA_POD_CHOICE_RANGE_Fraction(&fdef, &fleast, &fmost)))};
        const auto flags = static_cast<pw_stream_flags>(PW_STREAM_FLAG_MAP_BUFFERS | PW_STREAM_FLAG_DRIVER);
        ok = a.stream_connect(v->stream, PW_DIRECTION_OUTPUT, PW_ID_ANY, flags, params, 1) >= 0;
    }
    a.unlock(v->loop);
    if (!ok) {
        free_video(v);
        return nullptr;
    }
    return v;
}

// An app is showing this camera now.
int ll_vcam_watched(void *handle) {
    auto *v = static_cast<Video *>(handle);
    return v && v->streaming.load() ? 1 : 0;
}

int ll_vcam_alive(void *handle) {
    auto *v = static_cast<Video *>(handle);
    return v && !v->dead.load() ? 1 : 0;
}

void ll_vcam_push(void *handle, const std::uint8_t *pixels, std::size_t size) {
    auto *v = static_cast<Video *>(handle);
    if (!v || !pixels) return;
    {
        std::lock_guard<std::mutex> g(v->m);
        if (size != v->data.size()) return;
        std::memcpy(v->data.data(), pixels, size);
    }
    // This camera sets the pace: one turn per picture.
    auto &a = api();
    a.lock(v->loop);
    if (v->streaming.load()) a.trigger(v->stream);
    a.unlock(v->loop);
}

void ll_vcam_free(void *handle) { free_video(static_cast<Video *>(handle)); }

#endif
