// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// Where a stream's sound or pictures really come from. PipeWire's session
// manager (WirePlumber) decides what a stream is joined to, and may join it
// to something else than was asked: the default device when the one asked
// for isn't there, or whatever its sound settings say. Nothing may be sent
// that the person didn't pick, so a stream looks at its own links here, and
// keeps nothing that comes from anywhere else.
//
// Everything here runs on the stream's own loop (hold its lock elsewhere).
// Include only when LANTERN_HAVE_PIPEWIRE is defined.
#pragma once

#include <chrono>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <functional>
#include <map>
#include <set>
#include <string>

#include <pipewire/extensions/metadata.h>

#include "pw_api.h"

namespace lantern_pw {

// What PipeWire tells of nodes, links and default devices.
struct Watch {
    // What a stream may be fed by.
    enum Kind {
        Named,    // the device with the name `target`, and nothing else
        Speakers, // what an output plays (its monitor), never a microphone
        Number,   // the node numbered `node`, and nothing else
        Device,   // it's a device itself (`target` is its own name)
    } kind = Named;
    std::string target;
    std::uint32_t node = PW_ID_ANY;
    // For a Device: what the default device's entry is called
    // ("audio.sink"), and the silent device that stands in for it.
    std::string role, stand_in;
    // Called when anything changed.
    std::function<void()> changed;

    // PipeWire has told of everything there was at the start.
    bool synced = false;

    struct Link {
        std::uint32_t from, port, to;
    };
    std::map<std::uint32_t, std::string> nodes;
    std::map<std::uint32_t, Link> links;
    std::set<std::uint32_t> monitors; // ports
    std::set<std::uint32_t> devices;  // nodes other apps can pick

    // Which devices are the PC's default. PipeWire can leave a stream out
    // when it tells of a change while another program asks for the same
    // list, so the list is read afresh whenever something new is joined to a
    // Device (nothing passes until that's done), and twice more a moment
    // after that or after any device came or went.
    struct Defaults {
        bool is_default = false, is_picked = false, stand_in = false;
    } now, reading;
    bool read = false; // `now` is good
    int read_seq = -1;
    int again = 0;
    std::chrono::steady_clock::time_point again_at{};

    pw_core *core = nullptr;
    pw_registry *registry = nullptr;
    pw_proxy *settings = nullptr;
    std::uint32_t settings_id = PW_ID_ANY;
    std::string settings_type;
    spa_hook core_hook{}, registry_hook{}, settings_hook{};
    int seq = -1;

    bool fits(const Link &l) const {
        switch (kind) {
        case Named: {
            auto n = nodes.find(l.from);
            return n != nodes.end() && n->second == target;
        }
        case Speakers: return monitors.count(l.port) > 0;
        case Number: return l.from == node;
        case Device: return true;
        }
        return false;
    }
    // Is node `me` fed by anything it's not for (or that isn't known yet)?
    bool wrong(std::uint32_t me) const {
        for (auto &l : links)
            if (l.second.to == me && !fits(l.second)) return true;
        return false;
    }
    // Is it fed by what it's for, and by nothing else?
    bool right(std::uint32_t me) const {
        if (wrong(me)) return false;
        for (auto &l : links)
            if (l.second.to == me) return true;
        return false;
    }
    bool there() const {
        if (kind == Number) return nodes.count(node) > 0;
        if (kind != Named) return true;
        for (auto &n : nodes)
            if (n.second == target) return true;
        return false;
    }
    // A Device that every app plays to (or listens to) only because there's
    // no other one: nobody picked it.
    bool by_itself() const { return kind == Device && now.is_default && !now.is_picked; }
    // For a Device: it's known whether that is so.
    bool sure() const { return kind != Device || settings_id == PW_ID_ANY || read; }

    void read_again();
    // Called every few milliseconds.
    void turn() {
        if (again > 0 && std::chrono::steady_clock::now() >= again_at) {
            again--;
            again_at = std::chrono::steady_clock::now() + std::chrono::milliseconds(1200);
            read_again();
        }
    }
    void read_soon() {
        again = 2;
        again_at = std::chrono::steady_clock::now() + std::chrono::milliseconds(300);
    }

    bool start(pw_core *c);
    void stop();
};

namespace watch_events {

inline void told(Watch *w) {
    if (w->changed) w->changed();
}

inline int on_setting(void *data, std::uint32_t subject, const char *key, const char *, const char *value) {
    auto *w = static_cast<Watch *>(data);
    if (subject != 0) return 0;
    // The value is {"name":"..."}; the names looked for are Lantern Link's
    // own, which hold nothing that would be written differently there.
    auto is = [&](const std::string &name) { return value && !name.empty() && std::strstr(value, ("\"" + name + "\"").c_str()) != nullptr; };
    const std::string now = "default." + w->role, picked = "default.configured." + w->role;
    // No key: everything was cleared.
    if (!key || now == key) {
        w->reading.is_default = key && is(w->target);
        w->reading.stand_in = key && is(w->stand_in);
    }
    if (!key || picked == key) w->reading.is_picked = key && is(w->target);
    if (w->read_seq != -1) return 0; // told when all of it is read
    w->now = w->reading;
    told(w);
    return 0;
}

inline const pw_metadata_events &settings_events() {
    static const pw_metadata_events e = [] {
        pw_metadata_events x{};
        x.version = PW_VERSION_METADATA_EVENTS;
        x.property = on_setting;
        return x;
    }();
    return e;
}

inline void drop_settings(Watch *w) {
    if (!w->settings) return;
    spa_hook_remove(&w->settings_hook);
    api().proxy_destroy(w->settings);
    w->settings = nullptr;
}

inline void read_settings(Watch *w) {
    drop_settings(w);
    w->reading = {};
    w->settings = static_cast<pw_proxy *>(pw_registry_bind(w->registry, w->settings_id, w->settings_type.c_str(), PW_VERSION_METADATA, 0));
    if (!w->settings) return;
    w->settings_hook = {};
    pw_metadata_add_listener(reinterpret_cast<pw_metadata *>(w->settings), &w->settings_hook, &settings_events(), w);
    w->read_seq = pw_core_sync(w->core, PW_ID_CORE, 0);
}

inline void on_global(void *data, std::uint32_t id, std::uint32_t, const char *type, std::uint32_t, const spa_dict *props) {
    auto *w = static_cast<Watch *>(data);
    if (!type) return;
    auto text = [&](const char *key) {
        const char *v = props ? spa_dict_lookup(props, key) : nullptr;
        return v ? v : "";
    };
    auto number = [&](const char *key) {
        const char *v = text(key);
        return *v ? static_cast<std::uint32_t>(std::strtoul(v, nullptr, 10)) : PW_ID_ANY;
    };
    if (std::strcmp(type, PW_TYPE_INTERFACE_Node) == 0) {
        w->nodes[id] = text(PW_KEY_NODE_NAME);
        if (std::strncmp(text(PW_KEY_MEDIA_CLASS), "Audio/", 6) == 0) {
            w->devices.insert(id);
            w->read_soon();
        }
    } else if (std::strcmp(type, PW_TYPE_INTERFACE_Port) == 0) {
        if (std::strcmp(text(PW_KEY_PORT_MONITOR), "true") == 0) w->monitors.insert(id);
        else return;
    } else if (std::strcmp(type, PW_TYPE_INTERFACE_Link) == 0) {
        const Watch::Link l = {number(PW_KEY_LINK_OUTPUT_NODE), number(PW_KEY_LINK_OUTPUT_PORT), number(PW_KEY_LINK_INPUT_NODE)};
        w->links[id] = l;
        if (w->kind == Watch::Device) {
            // Joined to this one (known by its name)?
            auto mine = [&](std::uint32_t n) {
                auto at = w->nodes.find(n);
                return at == w->nodes.end() || at->second == w->target;
            };
            if (mine(l.from) || mine(l.to)) {
                w->read = false;
                w->read_again();
                w->read_soon();
            }
        }
    } else if (w->kind == Watch::Device && w->settings_id == PW_ID_ANY && std::strcmp(type, PW_TYPE_INTERFACE_Metadata) == 0
               && std::strcmp(text(PW_KEY_METADATA_NAME), "default") == 0) {
        w->settings_id = id;
        w->settings_type = type;
        read_settings(w);
    } else {
        return;
    }
    told(w);
}

inline void on_global_remove(void *data, std::uint32_t id) {
    auto *w = static_cast<Watch *>(data);
    if (w->settings_id != PW_ID_ANY && id == w->settings_id) {
        drop_settings(w);
        w->settings_id = PW_ID_ANY;
        w->now = w->reading = {};
        w->read = false;
        w->read_seq = -1;
    } else if (w->devices.erase(id)) {
        w->nodes.erase(id);
        w->read_soon();
    } else if (w->nodes.erase(id) + w->links.erase(id) + w->monitors.erase(id) == 0) return;
    told(w);
}

inline void on_done(void *data, std::uint32_t id, int seq) {
    auto *w = static_cast<Watch *>(data);
    if (id != PW_ID_CORE) return;
    if (seq == w->read_seq) {
        w->read_seq = -1;
        w->now = w->reading;
        w->read = true;
        told(w);
    }
    if (seq == w->seq && !w->synced) {
        w->synced = true;
        told(w);
    }
}

inline const pw_core_events &core_events() {
    static const pw_core_events e = [] {
        pw_core_events x{};
        x.version = PW_VERSION_CORE_EVENTS;
        x.done = on_done;
        return x;
    }();
    return e;
}

inline const pw_registry_events &registry_events() {
    static const pw_registry_events e = [] {
        pw_registry_events x{};
        x.version = PW_VERSION_REGISTRY_EVENTS;
        x.global = on_global;
        x.global_remove = on_global_remove;
        return x;
    }();
    return e;
}

} // namespace watch_events

inline bool Watch::start(pw_core *c) {
    if (!c) return false;
    registry = pw_core_get_registry(c, PW_VERSION_REGISTRY, 0);
    if (!registry) return false;
    core = c;
    pw_registry_add_listener(registry, &registry_hook, &watch_events::registry_events(), this);
    pw_core_add_listener(core, &core_hook, &watch_events::core_events(), this);
    seq = pw_core_sync(core, PW_ID_CORE, 0);
    return true;
}

inline void Watch::read_again() {
    if (settings_id != PW_ID_ANY) watch_events::read_settings(this);
}

// Before the core it watches goes.
inline void Watch::stop() {
    changed = nullptr;
    watch_events::drop_settings(this);
    if (core) spa_hook_remove(&core_hook);
    if (registry) {
        spa_hook_remove(&registry_hook);
        api().proxy_destroy(reinterpret_cast<pw_proxy *>(registry));
    }
    core = nullptr;
    registry = nullptr;
}

} // namespace lantern_pw
