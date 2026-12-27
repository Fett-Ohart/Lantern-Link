// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// A pretend desktop portal for trying src/video_linux.rs with no desktop:
// it says yes to a screen share and gives a moving picture through PipeWire
// (made with our own cpp/pw_video.cpp). Its first argument picks how it
// acts: "yes" (default), "no" (the person closes the dialog), "slow" (the
// dialog stays open), "end" (stops sharing after 2 seconds), "swap" (after
// 1.5 seconds a pretend webcam is joined to the one who watches, as a
// session manager could do).
//
//   g++ -std=c++17 -fPIC -DLANTERN_HAVE_PIPEWIRE tests/helpers/fake_portal.cpp cpp/pw_video.cpp \
//       $(pkg-config --cflags --libs Qt6DBus Qt6Core libpipewire-0.3) -o fake_portal
#include <QtCore/QCoreApplication>
#include <QtCore/QTimer>
#include <QtDBus/QtDBus>
#include <sys/socket.h>
#include <sys/un.h>
#include <vector>

extern "C" {
void *ll_vcam_new(const char *name, const char *label, std::uint32_t w, std::uint32_t h);
int ll_vcam_watched(void *);
void ll_vcam_push(void *, const std::uint8_t *, std::size_t);
void ll_vcam_free(void *);
}

struct Stream { uint node; QVariantMap details; };
Q_DECLARE_METATYPE(Stream)
Q_DECLARE_METATYPE(QList<Stream>)
QDBusArgument &operator<<(QDBusArgument &a, const Stream &s) { a.beginStructure(); a << s.node << s.details; a.endStructure(); return a; }
const QDBusArgument &operator>>(const QDBusArgument &a, Stream &s) { a.beginStructure(); a >> s.node >> s.details; a.endStructure(); return a; }

static QString how = QStringLiteral("yes");

struct Portal : QDBusVirtualObject {
    void *cam = nullptr, *webcam = nullptr;
    int turn = 0;
    QTimer pace;
    Portal() {
        QObject::connect(&pace, &QTimer::timeout, [this] {
            std::vector<std::uint8_t> p(640 * 480 * 4, 0);
            turn++;
            for (int y = 0; y < 480; y++) for (int x = 0; x < 640; x++) {
                auto *q = &p[static_cast<std::size_t>(y * 640 + x) * 4];
                q[0] = 200; q[1] = static_cast<std::uint8_t>(x < 320 ? 40 : 90); q[2] = static_cast<std::uint8_t>(turn * 3);
            }
            ll_vcam_push(cam, p.data(), p.size());
            // All white: unlike anything on the shared screen.
            std::fill(p.begin(), p.end(), std::uint8_t{255});
            ll_vcam_push(webcam, p.data(), p.size());
        });
    }
    ~Portal() override { ll_vcam_free(cam); ll_vcam_free(webcam); }
    // Join the webcam to whoever was shown the screen.
    void swap() {
        const int r = QProcess::execute(QStringLiteral("pw-link"), {QStringLiteral("fake_webcam"), QStringLiteral("lantern_link.video")});
        QProcess p;
        p.start(QStringLiteral("pw-link"), {QStringLiteral("-l")});
        p.waitForFinished(5000);
        qInfo("pw-link %d\n%s", r, p.readAllStandardOutput().constData());
    }
    QString introspect(const QString &) const override { return {}; }
    static uint node_of(const QByteArray &name) {
        QProcess p;
        p.start(QStringLiteral("pw-cli"), {QStringLiteral("ls"), QStringLiteral("Node")});
        p.waitForFinished(5000);
        uint id = 0;
        for (const QByteArray &l : p.readAllStandardOutput().split('\n')) {
            if (l.trimmed().startsWith("id ")) id = l.trimmed().mid(3).split(',').first().toUInt();
            if (l.contains("node.name") && l.contains(name)) return id;
        }
        return 0;
    }
    bool handleMessage(const QDBusMessage &m, const QDBusConnection &bus) override {
        QDBusConnection b = bus;
        const QString what = m.member();
        const auto args = m.arguments();
        qInfo("%s %s", qPrintable(m.path()), qPrintable(what));
        if (what == QLatin1String("Get")) {
            const QString p = args.value(1).toString();
            const uint v = p == QLatin1String("version") ? 5 : p == QLatin1String("AvailableSourceTypes") ? 3 : p == QLatin1String("AvailableCursorModes") ? 7 : 0;
            b.send(m.createReply(QVariant::fromValue(QDBusVariant(v))));
            return true;
        }
        if (what == QLatin1String("OpenPipeWireRemote")) {
            const int fd = ::socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
            sockaddr_un a{};
            a.sun_family = AF_UNIX;
            qstrncpy(a.sun_path, (qgetenv("XDG_RUNTIME_DIR") + "/pipewire-0").constData(), sizeof a.sun_path);
            if (::connect(fd, reinterpret_cast<sockaddr *>(&a), sizeof a) != 0) qWarning("no PipeWire");
            b.send(m.createReply(QVariant::fromValue(QDBusUnixFileDescriptor(fd))));
            return true;
        }
        if (what == QLatin1String("Close")) {
            if (m.path().contains(QLatin1String("/session/"))) pace.stop();
            b.send(m.createReply());
            return true;
        }
        const QVariantMap opt = qdbus_cast<QVariantMap>(args.last());
        QString me = m.service().mid(1);
        me.replace(QLatin1Char('.'), QLatin1Char('_'));
        const QString req = QStringLiteral("/org/freedesktop/portal/desktop/request/%1/%2").arg(me, opt.value(QStringLiteral("handle_token")).toString());
        const QString session = QStringLiteral("/org/freedesktop/portal/desktop/session/%1/s1").arg(me);
        b.send(m.createReply(QVariant::fromValue(QDBusObjectPath(req))));
        QVariantMap out;
        uint code = 0;
        if (what == QLatin1String("CreateSession")) out.insert(QStringLiteral("session_handle"), session);
        if (what == QLatin1String("SelectSources") && opt.value(QStringLiteral("types")).toUInt() == 0) code = 2;
        if (what == QLatin1String("Start")) {
            if (how == QLatin1String("slow")) return true;
            if (how == QLatin1String("no")) code = 1;
            else {
                if (how == QLatin1String("swap")) {
                    webcam = ll_vcam_new("fake_webcam", "Pretend webcam", 640, 480);
                    QTimer::singleShot(1500, [this] { swap(); });
                }
                if (!cam) cam = ll_vcam_new("fake_portal_screen", "Pretend shared screen", 640, 480);
                uint node = 0;
                for (int i = 0; i < 20 && node == 0; i++) { QThread::msleep(100); node = node_of("fake_portal_screen"); }
                pace.start(16);
                out.insert(QStringLiteral("streams"), QVariant::fromValue(QList<Stream>{{node, {{QStringLiteral("source_type"), 1u}}}}));
                if (how == QLatin1String("end")) QTimer::singleShot(2000, [b, session]() mutable {
                    QDBusMessage s = QDBusMessage::createSignal(session, QStringLiteral("org.freedesktop.portal.Session"), QStringLiteral("Closed"));
                    s << QVariantMap();
                    b.send(s);
                });
            }
        }
        QTimer::singleShot(30, [b, req, code, out]() mutable {
            QDBusMessage s = QDBusMessage::createSignal(req, QStringLiteral("org.freedesktop.portal.Request"), QStringLiteral("Response"));
            s << code << out;
            b.send(s);
        });
        return true;
    }
};

int main(int argc, char **argv) {
    QCoreApplication app(argc, argv);
    if (argc > 1) how = QString::fromLatin1(argv[1]);
    qDBusRegisterMetaType<Stream>();
    qDBusRegisterMetaType<QList<Stream>>();
    Portal p;
    QDBusConnection bus = QDBusConnection::sessionBus();
    bus.registerVirtualObject(QStringLiteral("/"), &p, QDBusConnection::SubPath);
    if (!bus.registerService(QStringLiteral("org.freedesktop.portal.Desktop"))) return 1;
    qInfo("ready");
    return app.exec();
}
