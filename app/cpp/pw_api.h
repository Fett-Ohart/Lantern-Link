// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// The few PipeWire functions Lantern Link uses, opened at run time with
// dlopen (not linked), so the app still starts on a computer without
// PipeWire. Include only when LANTERN_HAVE_PIPEWIRE is defined. (Adapted
// from Lantern Audio's cpp/pw_api.h.)
#pragma once

#include <dlfcn.h>
#include <pipewire/pipewire.h>
#include <spa/param/audio/format-utils.h>

namespace lantern_pw {

struct Api {
    bool ok = false;
    void *lib = nullptr;
    decltype(&pw_init) init = nullptr;
    decltype(&pw_thread_loop_new) loop_new = nullptr;
    decltype(&pw_thread_loop_start) loop_start = nullptr;
    decltype(&pw_thread_loop_stop) loop_stop = nullptr;
    decltype(&pw_thread_loop_destroy) loop_destroy = nullptr;
    decltype(&pw_thread_loop_lock) lock = nullptr;
    decltype(&pw_thread_loop_unlock) unlock = nullptr;
    decltype(&pw_thread_loop_signal) signal = nullptr;
    decltype(&pw_thread_loop_timed_wait) timed_wait = nullptr;
    decltype(&pw_thread_loop_get_loop) get_loop = nullptr;
    decltype(&pw_properties_new) props_new = nullptr;
    decltype(&pw_properties_set) props_set = nullptr;
    decltype(&pw_stream_new_simple) stream_new = nullptr;
    decltype(&pw_stream_connect) stream_connect = nullptr;
    decltype(&pw_stream_disconnect) stream_disconnect = nullptr;
    decltype(&pw_stream_destroy) stream_destroy = nullptr;
    decltype(&pw_stream_dequeue_buffer) dequeue = nullptr;
    decltype(&pw_stream_queue_buffer) queue = nullptr;
    decltype(&pw_stream_get_node_id) stream_node = nullptr;
    decltype(&pw_context_new) context_new = nullptr;
    decltype(&pw_context_connect) context_connect = nullptr;
    decltype(&pw_context_destroy) context_destroy = nullptr;
    decltype(&pw_core_disconnect) core_disconnect = nullptr;
    decltype(&pw_proxy_destroy) proxy_destroy = nullptr;
    // Only for video (cpp/pw_video.cpp).
    decltype(&pw_context_connect_fd) context_connect_fd = nullptr;
    decltype(&pw_stream_new) stream_new_on = nullptr;
    decltype(&pw_stream_add_listener) stream_listen = nullptr;
    decltype(&pw_stream_update_params) stream_params = nullptr;
    decltype(&pw_stream_trigger_process) trigger = nullptr;
    decltype(&pw_stream_set_active) stream_active = nullptr;
};

inline Api &api() {
    static Api a = [] {
        Api x;
        x.lib = dlopen("libpipewire-0.3.so.0", RTLD_NOW | RTLD_LOCAL);
        if (!x.lib) return x;
#define LANTERN_SYM(field, name) x.field = reinterpret_cast<decltype(x.field)>(dlsym(x.lib, #name)); if (!x.field) return x;
        LANTERN_SYM(init, pw_init)
        LANTERN_SYM(loop_new, pw_thread_loop_new)
        LANTERN_SYM(loop_start, pw_thread_loop_start)
        LANTERN_SYM(loop_stop, pw_thread_loop_stop)
        LANTERN_SYM(loop_destroy, pw_thread_loop_destroy)
        LANTERN_SYM(lock, pw_thread_loop_lock)
        LANTERN_SYM(unlock, pw_thread_loop_unlock)
        LANTERN_SYM(signal, pw_thread_loop_signal)
        LANTERN_SYM(timed_wait, pw_thread_loop_timed_wait)
        LANTERN_SYM(get_loop, pw_thread_loop_get_loop)
        LANTERN_SYM(props_new, pw_properties_new)
        LANTERN_SYM(props_set, pw_properties_set)
        LANTERN_SYM(stream_new, pw_stream_new_simple)
        LANTERN_SYM(stream_connect, pw_stream_connect)
        LANTERN_SYM(stream_disconnect, pw_stream_disconnect)
        LANTERN_SYM(stream_destroy, pw_stream_destroy)
        LANTERN_SYM(dequeue, pw_stream_dequeue_buffer)
        LANTERN_SYM(queue, pw_stream_queue_buffer)
        LANTERN_SYM(stream_node, pw_stream_get_node_id)
        LANTERN_SYM(context_new, pw_context_new)
        LANTERN_SYM(context_connect, pw_context_connect)
        LANTERN_SYM(context_destroy, pw_context_destroy)
        LANTERN_SYM(core_disconnect, pw_core_disconnect)
        LANTERN_SYM(proxy_destroy, pw_proxy_destroy)
        LANTERN_SYM(context_connect_fd, pw_context_connect_fd)
        LANTERN_SYM(stream_new_on, pw_stream_new)
        LANTERN_SYM(stream_listen, pw_stream_add_listener)
        LANTERN_SYM(stream_params, pw_stream_update_params)
        LANTERN_SYM(trigger, pw_stream_trigger_process)
        LANTERN_SYM(stream_active, pw_stream_set_active)
#undef LANTERN_SYM
        x.init(nullptr, nullptr);
        x.ok = true;
        return x;
    }();
    return a;
}

} // namespace lantern_pw
