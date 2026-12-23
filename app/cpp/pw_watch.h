// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// Where a stream's sound or pictures really come from. PipeWire's session
// manager (WirePlumber) decides what a stream is joined to, and may join it
// to something else than was asked: the default device when the one asked
// for isn't there, one it remembers from before, or whatever its sound
// settings say. Nothing may be sent that the person didn't pick, so a stream
// looks at its own links here, and keeps nothing that comes from anywhere
// else.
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
    using Clock = std::chrono::steady_clock;

    // What a stream may be joined to.
    enum Kind {
        // Fed by the device with the name `target`, and nothing else. (Its
        // sound may come through a filter, as noise removal does, as long as
        // the filter hears nothing but that device.)
        Named,
        // Fed by what the PC's default output plays, never by a microphone
        // or another output.
        Speakers,
        // Fed by the node numbered `node`, and nothing else.
        Number,
        // It's a device itself (`target` is its own name): only what a
        // person pointed at it, or everything when they made it the default.
        Sink,
        Source,
    } kind = Named;
    std::string target;
    std::uint32_t node = PW_ID_ANY;
    // Sink and Source: the silent device that takes in what would come here
    // without anyone pointing it here.
    std::string stand_in;
    // Called when anything changed.
    std::function<void()> changed;

    enum Fit { No, Unsure, Yes };

    std::uint32_t me = PW_ID_ANY; // the stream's own number, once known
    // PipeWire has told of everything there was at the start.
    bool synced = false;

    struct Link {
        std::uint32_t from, port, to;
        // Made by a person's patch bay, not by the session manager: those
        // outlive the program that made them, and don't name it then.
        bool by_hand;
    };
    struct Node {
        std::string name, serial;
        bool device = false; // one that apps can pick
        // Asked for only when it matters.
        pw_proxy *proxy = nullptr;
        spa_hook hook{};
        Watch *watch = nullptr;
        bool known = false;
        std::string wants, group;
    };
    std::map<std::uint32_t, Node> nodes;
    std::map<std::uint32_t, Link> links;
    std::set<std::uint32_t> monitors; // ports

    // Which devices are the PC's default, and which streams were pointed at
    // a device. PipeWire (1.0 at least) can leave a stream out when it tells
    // of a change while another program asks for the same list, and leaves
    // everyone out for good once a program stopped listening before it had
    // its first answer. So the list is read afresh whenever something new is
    // joined to this stream (nothing passes until that's done), and twice
    // more a moment after that or after any device came or went. And a
    // reading is never broken off here: the next one waits for its end, and
    // so does closing (`busy`).
    struct Settings {
        std::string out, in, picked_out, picked_in;
        std::map<std::uint32_t, std::string> object, node; // per stream
    } now, reading;
    bool read = false; // `now` is good
    int read_seq = -1;
    bool read_next = false; // once this reading is done
    int again = 0;
    Clock::time_point again_at{};
    int resets = 0;

    pw_core *core = nullptr;
    pw_registry *registry = nullptr;
    pw_proxy *settings = nullptr;
    std::uint32_t settings_id = PW_ID_ANY;
    std::map<std::uint32_t, std::string> programs; // by client number
    std::string manager; // the session manager's program
    std::string settings_type;
    spa_hook core_hook{}, registry_hook{}, settings_hook{};
    int seq = -1;

    bool device() const { return kind == Sink || kind == Source; }
    bool needs_settings() const { return device() || kind == Speakers; }
    // The link is one of this stream's, on the side that matters.
    bool mine(const Link &l) const { return me != PW_ID_ANY && (kind == Source ? l.from : l.to) == me; }
    const std::string &name_of(std::uint32_t id) const {
        static const std::string none;
        auto n = nodes.find(id);
        return n == nodes.end() ? none : n->second.name;
    }

    const Node *info(std::uint32_t id);
    Fit pointed(std::uint32_t id);
    Fit only(std::uint32_t id, const std::string &want, bool up, std::set<std::uint32_t> &seen, bool &found);
    Fit fits(const Link &l);
    // The worst of its links; `any` says whether it has one.
    Fit all(bool &any);
    bool there() const {
        if (kind == Number) return nodes.count(node) > 0;
        if (kind != Named) return true;
        for (auto &n : nodes)
            if (n.second.name == target) return true;
        return false;
    }
    bool sure() const { return !needs_settings() || settings_id == PW_ID_ANY || read; }
    // Does the silent device have to be there?
    bool wants_stand_in();
    void follow_default();

    void read_again();
    // Called every few milliseconds.
    void turn() {
        if (again > 0 && Clock::now() >= again_at) {
            again--;
            again_at = Clock::now() + std::chrono::milliseconds(1200);
            read_again();
        }
    }
    void read_soon() {
        again = 2;
        again_at = Clock::now() + std::chrono::milliseconds(300);
    }

    bool busy() const { return read_seq != -1; }

    bool start(pw_core *c);
    // Not while it's busy, unless PipeWire has gone.
    void stop();
};

namespace watch_events {

inline void told(Watch *w) {
    if (w->changed) w->changed();
}

// The name in {"name":"..."}; without the braces, the text as it is.
inline std::string name_in(const char *value) {
    if (!value) return {};
    const char *p = std::strstr(value, "\"name\"");
    if (!p) return value[0] == '{' ? std::string() : std::string(value);
    p = std::strchr(p + 6, ':');
    if (!p) return {};
    p = std::strchr(p, '"');
    if (!p) return {};
    std::string out;
    for (p++; *p && *p != '"'; p++) {
        if (*p == '\\' && p[1]) p++;
        out.push_back(*p);
    }
    return out;
}

inline int on_setting(void *data, std::uint32_t subject, const char *key, const char *, const char *value) {
    auto *w = static_cast<Watch *>(data);
    Watch::Settings &s = w->reading;
    const std::string v = name_in(value);
    // No key: everything about it was cleared.
    auto is = [&](const char *k) { return !key || std::strcmp(key, k) == 0; };
    if (subject == 0) {
        if (is("default.audio.sink")) s.out = key ? v : "";
        if (is("default.audio.source")) s.in = key ? v : "";
        if (is("default.configured.audio.sink")) s.picked_out = key ? v : "";
        if (is("default.configured.audio.source")) s.picked_in = key ? v : "";
    } else {
        auto put = [&](std::map<std::uint32_t, std::string> &m) {
            if (key && value) m[subject] = v;
            else m.erase(subject);
        };
        if (is("target.object")) put(s.object);
        if (is("target.node")) put(s.node);
    }
    if (w->read_seq != -1) return 0; // told when all of it is read
    w->now = s;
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

inline void on_node_info(void *data, const pw_node_info *info) {
    auto *n = static_cast<Watch::Node *>(data);
    // Most later ones hold no props.
    if (!info || !info->props || !(info->change_mask & PW_NODE_CHANGE_MASK_PROPS)) return;
    auto text = [&](const char *key) {
        const char *v = spa_dict_lookup(info->props, key);
        return std::string(v ? v : "");
    };
    n->known = true;
    n->wants = text(PW_KEY_TARGET_OBJECT);
    if (n->wants.empty()) n->wants = text("node.target");
    n->group = text(PW_KEY_NODE_LINK_GROUP);
    told(n->watch);
}

inline const pw_node_events &node_events() {
    static const pw_node_events e = [] {
        pw_node_events x{};
        x.version = PW_VERSION_NODE_EVENTS;
        x.info = on_node_info;
        return x;
    }();
    return e;
}

inline void drop_node(Watch::Node &n) {
    if (!n.proxy) return;
    spa_hook_remove(&n.hook);
    api().proxy_destroy(n.proxy);
    n.proxy = nullptr;
}

inline void drop_settings(Watch *w) {
    if (!w->settings) return;
    spa_hook_remove(&w->settings_hook);
    api().proxy_destroy(w->settings);
    w->settings = nullptr;
}

inline void read_settings(Watch *w) {
    w->read_next = false;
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
        Watch::Node &n = w->nodes[id];
        n.watch = w;
        n.name = text(PW_KEY_NODE_NAME);
        n.serial = text(PW_KEY_OBJECT_SERIAL);
        n.device = std::strncmp(text(PW_KEY_MEDIA_CLASS), "Audio/", 6) == 0;
        if (n.device) w->read_soon();
    } else if (std::strcmp(type, PW_TYPE_INTERFACE_Client) == 0) {
        w->programs[id] = text(PW_KEY_SEC_PID);
        return;
    } else if (std::strcmp(type, PW_TYPE_INTERFACE_Port) == 0) {
        if (std::strcmp(text(PW_KEY_PORT_MONITOR), "true") == 0) w->monitors.insert(id);
        else return;
    } else if (std::strcmp(type, PW_TYPE_INTERFACE_Link) == 0) {
        const std::uint32_t maker = number(PW_KEY_CLIENT_ID);
        auto by = w->programs.find(maker);
        const bool other = by != w->programs.end() && !by->second.empty() && by->second != w->manager;
        const bool by_hand = !w->manager.empty() && (maker == PW_ID_ANY || other);
        const Watch::Link l = {number(PW_KEY_LINK_OUTPUT_NODE), number(PW_KEY_LINK_OUTPUT_PORT), number(PW_KEY_LINK_INPUT_NODE), by_hand};
        w->links[id] = l;
        if (w->needs_settings() && (w->me == PW_ID_ANY || w->mine(l))) {
            w->read = false;
            w->read_again();
            w->read_soon();
        }
    } else if (w->needs_settings() && w->settings_id == PW_ID_ANY && std::strcmp(type, PW_TYPE_INTERFACE_Metadata) == 0
               && std::strcmp(text(PW_KEY_METADATA_NAME), "default") == 0) {
        w->settings_id = id;
        w->settings_type = type;
        auto by = w->programs.find(number(PW_KEY_CLIENT_ID));
        w->manager = by != w->programs.end() ? by->second : "";
        read_settings(w);
    } else {
        return;
    }
    told(w);
}

inline void on_global_remove(void *data, std::uint32_t id) {
    auto *w = static_cast<Watch *>(data);
    auto n = w->nodes.find(id);
    if (w->settings_id != PW_ID_ANY && id == w->settings_id) {
        drop_settings(w);
        w->settings_id = PW_ID_ANY;
        w->manager.clear();
        w->now = w->reading = {};
        w->read = w->read_next = false;
        w->read_seq = -1;
    } else if (n != w->nodes.end()) {
        if (n->second.device) w->read_soon();
        drop_node(n->second);
        w->nodes.erase(n);
        // Its number may be given to another.
        w->now.object.erase(id);
        w->now.node.erase(id);
    } else if (w->programs.erase(id) > 0) {
        return;
    } else if (w->links.erase(id) + w->monitors.erase(id) == 0) {
        return;
    }
    told(w);
}

inline void on_done(void *data, std::uint32_t id, int seq) {
    auto *w = static_cast<Watch *>(data);
    if (id != PW_ID_CORE) return;
    if (seq == w->read_seq) {
        w->read_seq = -1;
        w->now = w->reading;
        w->read = !w->read_next;
        if (w->read_next) read_settings(w);
        else told(w);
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

// All about a node, or nullptr while PipeWire is still asked.
inline const Watch::Node *Watch::info(std::uint32_t id) {
    auto at = nodes.find(id);
    if (at == nodes.end()) return nullptr;
    Node &n = at->second;
    if (!n.proxy && !n.known && registry) {
        n.proxy = static_cast<pw_proxy *>(pw_registry_bind(registry, id, PW_TYPE_INTERFACE_Node, PW_VERSION_NODE, 0));
        n.hook = {};
        if (n.proxy) pw_node_add_listener(reinterpret_cast<pw_node *>(n.proxy), &n.hook, &watch_events::node_events(), &n);
    }
    return n.known ? &n : nullptr;
}

// Did someone point this app at this device?
inline Watch::Fit Watch::pointed(std::uint32_t id) {
    auto own = nodes.find(me);
    if (own == nodes.end()) return Unsure;
    const std::string number = std::to_string(me);
    // In the PC's sound settings, which count more than the app's own word.
    // (-1 is no device: WirePlumber writes that itself, also for an app that
    // asks for the device that just became the default.)
    const auto told = [](const std::string &v) { return !v.empty() && v != "-1"; };
    auto o = now.object.find(id);
    if (o != now.object.end() && told(o->second)) return o->second == own->second.serial || o->second == own->second.name ? Yes : No;
    auto n = now.node.find(id);
    if (n != now.node.end() && told(n->second)) return n->second == number ? Yes : No;
    const Node *i = info(id);
    if (!i) return nodes.count(id) ? Unsure : No;
    return !i->wants.empty() && (i->wants == own->second.name || i->wants == own->second.serial || i->wants == number) ? Yes : No;
}

// Does all that node `id` gives (`up`) or gets come from (or go to) the
// device `want`, and nothing else? Filters in between are followed: one node
// with ways in and out, or two that name the same group.
inline Watch::Fit Watch::only(std::uint32_t id, const std::string &want, bool up, std::set<std::uint32_t> &seen, bool &found) {
    if (!want.empty() && name_of(id) == want) {
        found = true;
        return Yes;
    }
    if (!seen.insert(id).second) return Yes;
    const Node *i = info(id);
    if (!i) return nodes.count(id) ? Unsure : No;
    Fit worst = Yes;
    std::set<std::uint32_t> parts{id};
    if (!i->group.empty()) {
        for (auto &n : nodes) {
            const Node *other = info(n.first);
            if (!other) worst = Unsure;
            else if (other->group == i->group) parts.insert(n.first);
        }
    }
    bool any = false;
    for (auto &l : links) {
        if (parts.count(up ? l.second.to : l.second.from) == 0) continue;
        const std::uint32_t next = up ? l.second.from : l.second.to;
        // (What it's joined to here doesn't count as where it goes.)
        if (next == me) continue;
        if (!up && monitors.count(l.second.port) > 0) continue;
        any = true;
        const Fit f = only(next, want, up, seen, found);
        if (f < worst) worst = f;
    }
    // A source of its own, or an end: not what was asked for.
    return any ? worst : (worst == Unsure ? Unsure : No);
}

inline Watch::Fit Watch::fits(const Link &l) {
    std::set<std::uint32_t> seen;
    bool found = false;
    switch (kind) {
    case Named: {
        const Fit f = only(l.from, target, true, seen, found);
        return f == Yes && !found ? No : f;
    }
    case Speakers: {
        // An output's own copy of what it plays.
        if (monitors.count(l.port) == 0 || now.out.empty()) return No;
        const Fit f = only(l.from, now.out, false, seen, found);
        return f == Yes && !found ? No : f;
    }
    case Number: return l.from == node ? Yes : No;
    case Sink:
    case Source: {
        // The person made it the PC's own output (or microphone).
        if ((kind == Sink ? now.picked_out : now.picked_in) == target) return Yes;
        if (l.by_hand) return Yes;
        return pointed(kind == Sink ? l.from : l.to);
    }
    }
    return No;
}

inline Watch::Fit Watch::all(bool &any) {
    Fit worst = Yes;
    any = false;
    for (auto &l : links) {
        if (!mine(l.second)) continue;
        any = true;
        const Fit f = fits(l.second);
        if (f < worst) worst = f;
    }
    return worst;
}

inline bool Watch::wants_stand_in() {
    if (!device() || !synced) return false;
    const std::string &def = kind == Sink ? now.out : now.in, &picked = kind == Sink ? now.picked_out : now.picked_in;
    if (def == stand_in || (def == target && picked != target)) return true;
    bool any = false;
    if (sure() && all(any) == No) return true;
    // In use.
    for (auto &l : links)
        if (name_of(kind == Sink ? l.second.to : l.second.from) == stand_in) return true;
    return false;
}

// Everything you hear follows the default output, also when sound settings
// (or what they remember) moved it. Not for ever, should another program
// keep moving it.
inline void Watch::follow_default() {
    if (kind != Speakers || !settings || me == PW_ID_ANY || !read || resets >= 5) return;
    auto moved = [&](const std::map<std::uint32_t, std::string> &m) {
        auto at = m.find(me);
        return at != m.end() && !at->second.empty() && at->second != "-1";
    };
    const bool o = moved(now.object), n = moved(now.node);
    if (!o && !n) return;
    resets++;
    auto *m = reinterpret_cast<pw_metadata *>(settings);
    if (o) pw_metadata_set_property(m, me, "target.object", "Spa:Id", "-1");
    if (n) pw_metadata_set_property(m, me, "target.node", "Spa:Id", "-1");
    now.object.erase(me);
    now.node.erase(me);
    read_soon();
}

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
    if (settings_id == PW_ID_ANY) return;
    if (busy()) read_next = true;
    else watch_events::read_settings(this);
}

// Before the core it watches goes.
inline void Watch::stop() {
    changed = nullptr;
    for (auto &n : nodes) watch_events::drop_node(n.second);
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
