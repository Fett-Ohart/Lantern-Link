// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// Asks the desktop to let the person pick a screen or window to show, the
// way every app has to on Wayland: through the desktop portal's ScreenCast
// interface, over D-Bus. The desktop shows its own dialog; Lantern Link only
// ever sees what was picked there, and the desktop shows its own sign while
// it's shared. Written from the portal's public documentation.
//
// Each session lives on the thread that made it (the video's own).

#include "portal.h"

#include <QtCore/QTimer>
#include <QtCore/QCoreApplication>
#include <QtCore/QRandomGenerator>
#include <QtDBus/QDBusArgument>
#include <QtDBus/QDBusInterface>
#include <QtDBus/QDBusObjectPath>
#include <QtDBus/QDBusReply>
#include <QtDBus/QDBusUnixFileDescriptor>
#include <QtDBus/QDBusVariant>
#include <unistd.h>

extern "C" void *ll_vcap_new(int fd, std::uint32_t node);
extern "C" void ll_vcap_free(void *handle);

namespace {

const QString kService = QStringLiteral("org.freedesktop.portal.Desktop");
const QString kPath = QStringLiteral("/org/freedesktop/portal/desktop");
const QString kCast = QStringLiteral("org.freedesktop.portal.ScreenCast");
const QString kProps = QStringLiteral("org.freedesktop.DBus.Properties");

QString token() {
    return QStringLiteral("lantern_link_%1").arg(QRandomGenerator::system()->generate());
}

uint property(const QDBusConnection &bus, const char *name) {
    QDBusMessage m = QDBusMessage::createMethodCall(kService, kPath, kProps, QStringLiteral("Get"));
    m << kCast << QString::fromLatin1(name);
    // Not longer: a desktop without a portal shouldn't hold anything up.
    QDBusReply<QDBusVariant> r = bus.call(m, QDBus::Block, 3000);
    return r.isValid() ? r.value().variant().toUInt() : 0;
}

struct Shared {
    QString name;
    QDBusConnection bus;
    QString session;
    LanternPortalSession ends;
    void *video = nullptr;
    explicit Shared(const QString &n) : name(n), bus(QDBusConnection::connectToBus(QDBusConnection::SessionBus, n)) {}
    ~Shared() {
        ll_vcap_free(video);
        if (!session.isEmpty()) {
            QDBusMessage m = QDBusMessage::createMethodCall(kService, session, QStringLiteral("org.freedesktop.portal.Session"), QStringLiteral("Close"));
            bus.call(m, QDBus::Block, 1000);
        }
        QDBusConnection::disconnectFromBus(name);
    }
};

} // namespace

void LanternPortalCall::answered(uint code, const QVariantMap &results) {
    m_code = static_cast<int>(code);
    m_results = results;
    m_loop.quit();
}

int LanternPortalCall::run(const QString &method, QVariantList args, QVariantMap options, const volatile unsigned char *stop) {
    m_code = -1;
    const QString t = token();
    options.insert(QStringLiteral("handle_token"), t);
    args << options;
    // The answer comes as a signal on a path known beforehand; listening
    // before asking means it can't be missed.
    QString me = m_bus.baseService().mid(1);
    me.replace(QLatin1Char('.'), QLatin1Char('_'));
    QString path = QStringLiteral("/org/freedesktop/portal/desktop/request/%1/%2").arg(me, t);
    const QString iface = QStringLiteral("org.freedesktop.portal.Request");
    const QString signal = QStringLiteral("Response");
    m_bus.connect(kService, path, iface, signal, this, SLOT(answered(uint, QVariantMap)));
    QDBusMessage m = QDBusMessage::createMethodCall(kService, kPath, kCast, method);
    m.setArguments(args);
    QDBusReply<QDBusObjectPath> r = m_bus.call(m, QDBus::Block, 30000);
    if (!r.isValid()) {
        m_bus.disconnect(kService, path, iface, signal, this, SLOT(answered(uint, QVariantMap)));
        return 2;
    }
    // Very old portals pick their own path.
    if (r.value().path() != path) {
        m_bus.disconnect(kService, path, iface, signal, this, SLOT(answered(uint, QVariantMap)));
        path = r.value().path();
        m_bus.connect(kService, path, iface, signal, this, SLOT(answered(uint, QVariantMap)));
    }
    QTimer look;
    QObject::connect(&look, &QTimer::timeout, &m_loop, [&] { if (*stop) m_loop.quit(); });
    look.start(50);
    if (m_code < 0 && !*stop) m_loop.exec();
    m_bus.disconnect(kService, path, iface, signal, this, SLOT(answered(uint, QVariantMap)));
    if (m_code < 0) {
        // Given up here: take the desktop's dialog away.
        m_bus.call(QDBusMessage::createMethodCall(kService, path, iface, QStringLiteral("Close")), QDBus::NoBlock);
        return 1;
    }
    return m_code;
}

extern "C" {

// What the desktop can share: 1 screens, 2 windows, 0 nothing (no portal,
// or one without screen sharing).
int ll_portal_kinds() {
    const QString name = token();
    uint kinds = 0;
    {
        QDBusConnection bus = QDBusConnection::connectToBus(QDBusConnection::SessionBus, name);
        if (bus.isConnected() && property(bus, "version") > 0) kinds = property(bus, "AvailableSourceTypes");
    }
    QDBusConnection::disconnectFromBus(name);
    return static_cast<int>(kinds & 3);
}

// Let the person pick. `kind`: 1 a screen, 2 a window. Waits until they did.
// *why: 0 it worked, 1 they closed the dialog, 2 it can't be done here.
void *ll_portal_open(int kind, const volatile unsigned char *stop, int *why) {
    *why = 2;
    auto *s = new Shared(token());
    auto fail = [&](int code) -> void * {
        *why = code == 1 ? 1 : 2;
        delete s;
        return nullptr;
    };
    if (!s->bus.isConnected()) return fail(2);
    LanternPortalCall call(s->bus);
    int code = call.run(QStringLiteral("CreateSession"), {}, {{QStringLiteral("session_handle_token"), token()}}, stop);
    if (code != 0) return fail(code);
    s->session = call.results().value(QStringLiteral("session_handle")).toString();
    if (s->session.isEmpty()) return fail(2);
    s->bus.connect(kService, s->session, QStringLiteral("org.freedesktop.portal.Session"), QStringLiteral("Closed"), &s->ends, SLOT(closed(QVariantMap)));
    const QVariant session = QVariant::fromValue(QDBusObjectPath(s->session));
    QVariantMap want{{QStringLiteral("types"), static_cast<uint>(kind)}, {QStringLiteral("multiple"), false}};
    // The mouse pointer drawn into the picture, where the desktop can.
    if (property(s->bus, "AvailableCursorModes") & 2) want.insert(QStringLiteral("cursor_mode"), 2u);
    code = call.run(QStringLiteral("SelectSources"), {session}, want, stop);
    if (code != 0) return fail(code);
    code = call.run(QStringLiteral("Start"), {session, QString()}, {}, stop);
    if (code != 0) return fail(code);
    // streams: a list of (number, details); the first is the one picked.
    uint node = 0;
    bool have = false;
    const QVariant streams = call.results().value(QStringLiteral("streams"));
    if (streams.canConvert<QDBusArgument>()) {
        const QDBusArgument a = streams.value<QDBusArgument>();
        if (a.currentType() == QDBusArgument::ArrayType) {
            a.beginArray();
            if (!a.atEnd()) {
                QVariantMap details;
                a.beginStructure();
                a >> node >> details;
                a.endStructure();
                have = true;
            }
        }
    }
    if (!have) return fail(2);
    QDBusMessage m = QDBusMessage::createMethodCall(kService, kPath, kCast, QStringLiteral("OpenPipeWireRemote"));
    m << session << QVariantMap();
    QDBusReply<QDBusUnixFileDescriptor> fd = s->bus.call(m, QDBus::Block, 10000);
    if (!fd.isValid() || !fd.value().isValid()) return fail(2);
    s->video = ll_vcap_new(::dup(fd.value().fileDescriptor()), node);
    if (!s->video) return fail(2);
    *why = 0;
    return s;
}

// The capture to read pictures from (ll_vcap_wait, ll_vcap_copy).
void *ll_portal_video(void *handle) { return static_cast<Shared *>(handle)->video; }

// Whether the desktop ended it. Call from the thread that opened it.
int ll_portal_ended(void *handle) {
    auto *s = static_cast<Shared *>(handle);
    // Signals for this thread's objects are handed out here.
    QEventLoop().processEvents(QEventLoop::AllEvents);
    return s->ends.ended ? 1 : 0;
}

void ll_portal_free(void *handle) { delete static_cast<Shared *>(handle); }

}
