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
// It looks through a connection of its own, which has no stream or device.
// That's needed: PipeWire (1.0 at least) reads nothing more from a program
// that asked for the sound settings until the session manager has answered.
// Should that program own a stream which the session manager is just setting
// up, both wait for each other, and no program can read the settings again.
//
// Everything here runs on the stream's own loop (hold its lock elsewhere).
// Include only when LANTERN_HAVE_PIPEWIRE is defined.
#pragma once

#include <atomic>
#include <cerrno>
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
        // Fed by the apps that play on the PC's default output, but not by
        // Lantern Link's own sound there. The session manager can't do that,
        // so this makes the links itself (see `mirror`).
        Others,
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
        std::uint32_t from, port, to, to_port;
        // Made by a person, in a patch bay: those outlive the program that
        // made them, and don't name one. The session manager's do, and so do
        // those of apps that join themselves to the default device.
        bool by_hand;
    };
    struct Node {
        std::string name, serial;
        std::string type;    // its media class
        bool device = false; // one that apps can pick
        // Asked for only when it matters.
        pw_proxy *proxy = nullptr;
        spa_hook hook{};
        Watch *watch = nullptr;
        bool known = false;
        std::string wants, wants_old, group;
    };
    std::map<std::uint32_t, Node> nodes;
    std::map<std::uint32_t, Link> links;
    std::set<std::uint32_t> monitors; // ports

    // Others: every port there is, the links made here (by the app's port and
    // the side of this stream it goes to), and the ports ever linked.
    struct Port {
        std::uint32_t node;
        bool in;
        std::string channel;
    };
    std::map<std::uint32_t, Port> ports;
    std::map<std::pair<std::uint32_t, std::uint32_t>, pw_proxy *> made;
    std::set<std::uint32_t> ours;

    // Which devices are the PC's default, and which streams were pointed at
    // a device. PipeWire (1.0 at least) leaves everyone out when it tells of
    // a change while another program asks for the same list, and does so for
    // good once a program stopped listening before it had its first answer.
    // So the list is read afresh twice a moment after something was joined to
    // this stream, or a device came or went (and not at once, or it would be
    // this reading that others miss a change for). And a reading is never
    // broken off here: the next one waits for its end, and so does closing.
    struct Settings {
        std::string out, in, picked_out, picked_in;
        std::map<std::uint32_t, std::string> object, node; // per stream
    } now, reading;
    bool read = false; // `now` is good
    int read_seq = -1;
    bool read_next = false; // once this reading is done
    int again = 0;
    Clock::time_point again_at{};
    bool astray = false; // to be told to follow the default again
    Clock::time_point astray_at{};

    pw_context *context = nullptr;
    pw_core *core = nullptr;
    bool gone = false; // PipeWire went away
    pw_registry *registry = nullptr;
    pw_proxy *settings = nullptr;
    std::uint32_t settings_id = PW_ID_ANY;
    std::string settings_type;
    spa_hook core_hook{}, registry_hook{}, settings_hook{};
    int seq = -1;

    bool device() const { return kind == Sink || kind == Source; }
    bool needs_settings() const { return device() || kind == Speakers || kind == Others; }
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
    // There are no speakers: only the silent device that stands in for some.
    bool no_speakers() const { return (kind == Speakers || kind == Others) && now.out.rfind("lantern_link.none.", 0) == 0; }
    bool sure() const { return !needs_settings() || settings_id == PW_ID_ANY || read; }
    // Does the silent device have to be there?
    bool wants_stand_in();
    void follow_default();
    void mirror();
    bool links_to_a_sink(std::uint32_t port) const;
    std::set<std::uint32_t> together(std::uint32_t id, bool &sure);
    bool has_ours(std::uint32_t id, std::set<std::uint32_t> &seen, bool &sure);
    void apps_behind(const Link &l, std::set<std::uint32_t> &seen, std::map<std::uint32_t, std::uint32_t> &out, bool &sure);
    // Lantern Link's own playing goes into this device: with the device as
    // the PC's main output, say. Passed on, it would be an echo.
    bool hears_ours() const {
        for (auto &l : links)
            if (kind == Sink && mine(l.second) && ours_by_name(l.second.from)) return true;
        return false;
    }
    bool ours_by_name(std::uint32_t id) const { return name_of(id).rfind("lantern_link.", 0) == 0; }

    void read_again();
    // Called every few milliseconds.
    void turn() {
        mirror();
        if (again > 0 && Clock::now() >= again_at) {
            again--;
            again_at = Clock::now() + std::chrono::milliseconds(1500);
            read_again();
        }
        if (astray && Clock::now() >= astray_at) {
            astray = false;
            follow_default();
        }
    }
    void read_soon() {
        if (!needs_settings()) return;
        again = 2;
        again_at = Clock::now() + std::chrono::milliseconds(400);
    }

    bool busy() const { return read_seq != -1 && !gone; }

    bool start(pw_loop *loop);
    // Not while it's busy.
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
    if (w->read_seq != -1) { // told when all of it is read
        // Other speakers than before, or none: what's joined now is no
        // longer right, so nothing passes until then.
        if ((w->kind == Watch::Speakers || w->kind == Watch::Others) && w->read && subject == 0 && is("default.audio.sink") && s.out != w->now.out) {
            w->read = false;
            told(w);
        }
        return 0;
    }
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
    n->wants_old = text("node.target");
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
        n.type = text(PW_KEY_MEDIA_CLASS);
        n.device = n.type.rfind("Audio/", 0) == 0;
        if (n.device) w->read_soon();
    } else if (std::strcmp(type, PW_TYPE_INTERFACE_Port) == 0) {
        const bool monitor = std::strcmp(text(PW_KEY_PORT_MONITOR), "true") == 0;
        if (monitor) w->monitors.insert(id);
        if (w->kind == Watch::Others) w->ports[id] = {number(PW_KEY_NODE_ID), std::strcmp(text(PW_KEY_PORT_DIRECTION), "in") == 0, text(PW_KEY_AUDIO_CHANNEL)};
        else if (!monitor) return;
    } else if (std::strcmp(type, PW_TYPE_INTERFACE_Link) == 0) {
        const Watch::Link l = {number(PW_KEY_LINK_OUTPUT_NODE), number(PW_KEY_LINK_OUTPUT_PORT), number(PW_KEY_LINK_INPUT_NODE), number(PW_KEY_LINK_INPUT_PORT), number(PW_KEY_CLIENT_ID) == PW_ID_ANY};
        w->links[id] = l;
        // (Others: an app that was joined to an output, since that may be
        // because another one is the default now.)
        auto to = w->nodes.find(l.to);
        if (w->kind == Watch::Others ? l.to != w->me && to != w->nodes.end() && to->second.device : w->me == PW_ID_ANY || w->mine(l)) w->read_soon();
    } else if (w->needs_settings() && w->settings_id == PW_ID_ANY && std::strcmp(type, PW_TYPE_INTERFACE_Metadata) == 0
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
    auto n = w->nodes.find(id);
    if (w->settings_id != PW_ID_ANY && id == w->settings_id) {
        drop_settings(w);
        w->settings_id = PW_ID_ANY;
        w->now = w->reading = {};
        w->read = w->read_next = false;
        w->read_seq = -1;
    } else if (n != w->nodes.end()) {
        if (n->second.device) w->read_soon();
        drop_node(n->second);
        w->nodes.erase(n);
        // Its number may be given to another.
        for (auto *s : {&w->now, &w->reading}) {
            s->object.erase(id);
            s->node.erase(id);
        }
    } else if (w->links.erase(id) + w->monitors.erase(id) + w->ports.erase(id) == 0) {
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
        w->read = true;
        if (w->read_next) read_settings(w);
        told(w);
    }
    if (seq == w->seq && !w->synced) {
        w->synced = true;
        told(w);
    }
}

inline void on_error(void *data, std::uint32_t id, int, int res, const char *) {
    auto *w = static_cast<Watch *>(data);
    if (id != PW_ID_CORE || res != -EPIPE) return;
    w->gone = true;
    told(w);
}

inline const pw_core_events &core_events() {
    static const pw_core_events e = [] {
        pw_core_events x{};
        x.version = PW_VERSION_CORE_EVENTS;
        x.done = on_done;
        x.error = on_error;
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
    // -1 there is no device: it was moved back to the default one. While
    // Link's own is that, WirePlumber wrote it itself, for an app that asks
    // for this device.
    const bool own_default = (kind == Sink ? now.out : now.in) == target;
    const auto told = [&](const std::string &v) { return !v.empty() && (v != "-1" || !own_default); };
    auto o = now.object.find(id);
    if (o != now.object.end() && told(o->second)) return o->second == own->second.serial || o->second == own->second.name ? Yes : No;
    auto n = now.node.find(id);
    if (n != now.node.end() && told(n->second)) return n->second == number ? Yes : No;
    const Node *i = info(id);
    if (!i) return nodes.count(id) ? Unsure : No;
    // A device that plays on every output there is ("combined") asks for this
    // one by itself.
    if (i->group.rfind("combine-", 0) == 0) return No;
    const std::string &w = i->wants.empty() ? i->wants_old : i->wants;
    return !w.empty() && (w == own->second.name || w == (i->wants.empty() ? number : own->second.serial)) ? Yes : No;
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
        if (monitors.count(l.port) == 0 || now.out.empty() || no_speakers()) return No;
        const Fit f = only(l.from, now.out, false, seen, found);
        return f == Yes && !found ? No : f;
    }
    case Others: return ours.count(l.port) > 0 ? Yes : No;
    case Number: return l.from == node ? Yes : No;
    case Sink:
    case Source: {
        if (kind == Sink && ours_by_name(l.from)) return No;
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
    // With just one other device it has to be there before that one goes.
    // WirePlumber would make Link's own the default at once, and forget
    // then which apps were pointed at it.
    int others = 0;
    for (auto &n : nodes)
        if ((kind == Sink ? n.second.type == "Audio/Sink" : n.second.type == "Audio/Source" || n.second.type == "Audio/Source/Virtual") && n.second.name.rfind("lantern_link.", 0) != 0) others++;
    if (others < 2) return true;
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
// (or what they remember) moved it. At most a few times a minute, should
// another program keep moving it. And not at once: with the session manager still at work on
// the first move, other apps could stop playing.
inline void Watch::follow_default() {
    if (kind != Speakers || !settings || me == PW_ID_ANY || !read) return;
    auto moved = [&](const std::map<std::uint32_t, std::string> &m) {
        auto at = m.find(me);
        return at != m.end() && !at->second.empty() && at->second != "-1";
    };
    const bool o = moved(now.object), n = moved(now.node);
    if (!o && !n) return;
    // For all streams together, since one that stays astray is opened anew.
    static std::atomic<std::int64_t> from{0};
    static std::atomic<int> times{0};
    const std::int64_t minute = std::chrono::duration_cast<std::chrono::minutes>(Clock::now().time_since_epoch()).count();
    if (from.exchange(minute) != minute) times.store(0);
    if (times.fetch_add(1) >= 5) return;
    auto *m = reinterpret_cast<pw_metadata *>(settings);
    if (o) pw_metadata_set_property(m, me, "target.object", "Spa:Id", "-1");
    if (n) pw_metadata_set_property(m, me, "target.node", "Spa:Id", "-1");
    for (auto *s : {&now, &reading}) {
        s->object.erase(me);
        s->node.erase(me);
    }
    read_soon();
}

// The nodes that make up one program's filter with node `id`: those of the same
// link group. Lantern Audio's name none, but belong together all the same.
inline std::set<std::uint32_t> Watch::together(std::uint32_t id, bool &sure) {
    std::set<std::uint32_t> parts{id};
    const bool audio = name_of(id).rfind("lantern_audio.", 0) == 0;
    const Node *i = info(id);
    if (!i) sure = false;
    const std::string group = i ? i->group : "";
    if (!audio && group.empty()) return parts;
    for (auto &n : nodes) {
        if (audio && n.second.name.rfind("lantern_audio.", 0) == 0) parts.insert(n.first);
        if (group.empty()) continue;
        const Node *other = info(n.first);
        if (!other) sure = false;
        else if (other->group == group) parts.insert(n.first);
    }
    return parts;
}

// Is Lantern Link's own sound in what node `id` plays?
inline bool Watch::has_ours(std::uint32_t id, std::set<std::uint32_t> &seen, bool &sure) {
    if (ours_by_name(id)) return true;
    if (!seen.insert(id).second) return false;
    const auto parts = together(id, sure);
    for (auto &l : links)
        if (parts.count(l.second.to) > 0 && l.second.from != me && has_ours(l.second.from, seen, sure)) return true;
    return false;
}

// The ports to take what comes through the link `l` from, and the port each
// plays into. Usually that's the app's own. When a program in between
// (EasyEffects, or Lantern Audio) has Lantern Link's sound in it too, the apps
// that play into that program are taken in its place, without its effects.
inline void Watch::apps_behind(const Link &l, std::set<std::uint32_t> &seen, std::map<std::uint32_t, std::uint32_t> &out, bool &sure) {
    auto from = nodes.find(l.from);
    if (from == nodes.end() || ours_by_name(l.from) || l.from == me) return;
    // (A microphone isn't something this PC plays.)
    if (from->second.type.rfind("Audio/Source", 0) == 0) return;
    std::set<std::uint32_t> been;
    if (!has_ours(l.from, been, sure)) {
        out[l.port] = l.to_port;
        return;
    }
    if (!seen.insert(l.from).second) return;
    const auto parts = together(l.from, sure);
    for (std::uint32_t p : parts) seen.insert(p);
    for (auto &at : links)
        if (parts.count(at.second.to) > 0 && parts.count(at.second.from) == 0) apps_behind(at.second, seen, out, sure);
}

// Join this stream to every app that plays on the default output, and to no
// other. What the apps play is taken before it gets there, so Lantern Link's
// own sound, which plays there too, is never sent back as an echo.
inline void Watch::mirror() {
    if (kind != Others || !core || gone) return;
    std::map<std::string, std::uint32_t> mine_in;
    for (auto &p : ports)
        if (me != PW_ID_ANY && p.second.node == me && p.second.in) mine_in[p.second.channel] = p.first;
    std::set<std::pair<std::uint32_t, std::uint32_t>> want;
    const bool known = synced && read && !now.out.empty() && !no_speakers() && mine_in.count("FL") && mine_in.count("FR");
    bool sure = true;
    if (known) {
        std::map<std::uint32_t, std::uint32_t> apps;
        std::set<std::uint32_t> seen;
        for (auto &at : links) {
            auto to = nodes.find(at.second.to);
            if (to == nodes.end() || to->second.name != now.out || to->second.type.rfind("Audio/Sink", 0) != 0) continue;
            apps_behind(at.second, seen, apps, sure);
        }
        for (auto &app : apps) {
            // By where it plays, else by what it is: the left ones, the right
            // ones, and all others (a middle, or just one) on both sides.
            auto side = [&](std::uint32_t id) {
                auto p = ports.find(id);
                return p == ports.end() ? std::string() : p->second.channel;
            };
            std::string c = side(app.second);
            if (c.empty() || c.rfind("AUX", 0) == 0) c = side(app.first);
            const bool left = c.size() > 1 && c.back() == 'L', right = c.size() > 1 && c.back() == 'R';
            if (!right) want.insert({app.first, mine_in["FL"]});
            if (!left) want.insert({app.first, mine_in["FR"]});
        }
    }
    for (auto at = made.begin(); at != made.end();) {
        // (While the default output is read again, what's there stays.)
        if (want.count(at->first) > 0 || (!read && links_to_a_sink(at->first.first))) {
            ++at;
            continue;
        }
        api().proxy_destroy(at->second);
        at = made.erase(at);
    }
    // Not before it's clear what plays: the answer comes in a moment.
    if (!sure) return;
    for (auto &w : want) {
        if (made.count(w) > 0) continue;
        const std::string from = std::to_string(w.first), to = std::to_string(w.second);
        const spa_dict_item items[] = {
            SPA_DICT_ITEM_INIT(PW_KEY_LINK_OUTPUT_PORT, from.c_str()),
            SPA_DICT_ITEM_INIT(PW_KEY_LINK_INPUT_PORT, to.c_str()),
            SPA_DICT_ITEM_INIT(PW_KEY_OBJECT_LINGER, "false"),
        };
        const spa_dict props = SPA_DICT_INIT_ARRAY(items);
        ours.insert(w.first);
        auto *link = static_cast<pw_proxy *>(pw_core_create_object(core, "link-factory", PW_TYPE_INTERFACE_Link, PW_VERSION_LINK, &props, 0));
        if (link) made[w] = link;
    }
}

// Whether an app's port still plays on the output that was the default.
inline bool Watch::links_to_a_sink(std::uint32_t port) const {
    for (auto &l : links)
        if (l.second.port == port && l.second.to != me && name_of(l.second.to) == now.out) return true;
    return false;
}

inline bool Watch::start(pw_loop *loop) {
    context = api().context_new(loop, nullptr, 0);
    if (!context) return false;
    core = api().context_connect(context, nullptr, 0);
    if (!core) return false;
    registry = pw_core_get_registry(core, PW_VERSION_REGISTRY, 0);
    if (!registry) return false;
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

inline void Watch::stop() {
    changed = nullptr;
    for (auto &l : made) api().proxy_destroy(l.second);
    made.clear();
    for (auto &n : nodes) watch_events::drop_node(n.second);
    watch_events::drop_settings(this);
    if (registry) {
        spa_hook_remove(&core_hook);
        spa_hook_remove(&registry_hook);
        api().proxy_destroy(reinterpret_cast<pw_proxy *>(registry));
    }
    if (core) api().core_disconnect(core);
    if (context) api().context_destroy(context);
    registry = nullptr;
    core = nullptr;
    context = nullptr;
}

} // namespace lantern_pw
