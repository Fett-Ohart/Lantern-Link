// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// The app object Lantern Link runs on.
//
// It is a QApplication (Qt Widgets), not just a QGuiApplication. KDE Plasma
// builds the tray menu out of Qt Widgets, and Qt stops the whole app at
// start-up if Widgets wasn't set up first. The window itself is all QML.
#include <QtWidgets/QApplication>
#include <QtWidgets/QFileDialog>
#include <QtWidgets/QSystemTrayIcon>
#include <QtGui/QIcon>
#include <QtGui/QSessionManager>
#include <QtGui/QWindow>
#include <QtCore/QPointer>
#include <QtCore/QStandardPaths>
#include <QtCore/QString>
#include <QtCore/QUrl>
#include <QtQml/QQmlApplicationEngine>
#include <QtCore/QSocketNotifier>

#include <csignal>
#include <fcntl.h>
#include <sys/socket.h>
#include <unistd.h>

namespace {
// QApplication keeps a reference to argc and argv for its whole life.
int g_argc = 1;
char g_name[] = "lantern-link";
char* g_argv[] = { g_name, nullptr };

// The system ending the app (log out, shut down, SteamOS switching to Game
// Mode) sends SIGTERM. The handler only writes a byte; the event loop then
// ends normally, so Link closes properly and the router's way in is closed.
int g_signal_fds[2] = { -1, -1 };

void on_signal(int)
{
    const char one = 1;
    if (g_signal_fds[0] >= 0) {
        ssize_t n = ::write(g_signal_fds[0], &one, 1);
        (void)n;
    }
}
}

extern "C" {

// src/core.rs: the files picked, one address on each line.
void lantern_link_files_picked(const char* pc, const char* list);

// The desktop's own window for picking files, or one folder. It answers later, through
// lantern_link_files_picked; closing it answers nothing.
void lantern_link_pick_files(const char* what_utf8, const char* title_utf8, int folder)
{
    static QPointer<QFileDialog> open;
    static QUrl last_place[2];
    QUrl& last = last_place[folder ? 1 : 0];
    if (open) {
        open->raise();
        open->activateWindow();
        return;
    }
    auto* d = new QFileDialog(nullptr, QString::fromUtf8(title_utf8));
    open = d;
    d->setAttribute(Qt::WA_DeleteOnClose);
    d->setFileMode(folder ? QFileDialog::Directory : QFileDialog::ExistingFiles);
    if (folder)
        d->setOption(QFileDialog::ShowDirsOnly);
    // Only what's on this PC, not a phone or a server in the file manager.
    d->setSupportedSchemes({ QStringLiteral("file") });
    d->setDirectoryUrl(last.isValid() ? last
                                      : QUrl::fromLocalFile(QStandardPaths::writableLocation(QStandardPaths::HomeLocation)));
    const QByteArray what(what_utf8);
    // (Its own signals for picked files differ: Qt 6.4's own window only
    // tells of paths, a desktop's only of addresses.)
    QObject::connect(d, &QDialog::accepted, d, [what, d, folder, &last] {
        last = d->directoryUrl();
        QByteArray list;
        QList<QUrl> urls = d->selectedUrls();
        // Qt's own window can also name the folder it is in, beside what was
        // picked there.
        if (urls.size() > 1)
            urls.removeAll(d->directoryUrl());
        if (folder)
            urls = urls.mid(urls.size() - 1);
        for (const QUrl& u : urls)
            list += u.toEncoded() + '\n';
        lantern_link_files_picked(what.constData(), list.constData());
    });
    if (QWindow* w = QGuiApplication::focusWindow()) {
        d->winId(); // makes its window, so it can belong to ours
        if (d->windowHandle())
            d->windowHandle()->setTransientParent(w);
    }
    d->setWindowModality(Qt::ApplicationModal);
    d->open();
}

void* lantern_link_app_new(const char* name_utf8)
{
    auto* app = new QApplication(g_argc, g_argv);
    app->setApplicationName(QString::fromUtf8(name_utf8));
    // Main.qml quits when its window is closed for good. Closing a video
    // window while that one waits in the tray must not.
    app->setQuitOnLastWindowClosed(false);
    // The installed desktop entry and icon share this name (see
    // packaging/linux), so the taskbar and Alt-Tab match the window to its
    // entry in the app menu.
    app->setDesktopFileName(QStringLiteral("io.github.fett_ohart.LanternLink"));
    // The icon on the window, the taskbar and Alt-Tab: the installed icon
    // if there is one, else the app's own picture.
    app->setWindowIcon(QIcon::fromTheme(QStringLiteral("io.github.fett_ohart.LanternLink"),
        QIcon(QStringLiteral(":/qt/qml/LanternLink/qml/LanternLink/images/lantern-link-256.png"))));
    // The desktop mustn't bring Lantern Link back when it restores a
    // session: its own login entry starts it (in the tray), and a second
    // start from the session would race it.
    QObject::connect(app, &QGuiApplication::saveStateRequest, app, [](QSessionManager& m) {
        m.setRestartHint(QSessionManager::RestartNever);
    });
    QObject::connect(app, &QGuiApplication::commitDataRequest, app, [](QSessionManager& m) {
        m.setRestartHint(QSessionManager::RestartNever);
    });
    if (::socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK, 0, g_signal_fds) == 0) {
        auto* n = new QSocketNotifier(g_signal_fds[1], QSocketNotifier::Read, app);
        QObject::connect(n, &QSocketNotifier::activated, app, [] {
            char buf[16];
            while (::read(g_signal_fds[1], buf, sizeof buf) > 0) { }
            QCoreApplication::exit(0);
        });
        struct sigaction sa {};
        sa.sa_handler = on_signal;
        sigemptyset(&sa.sa_mask);
        sa.sa_flags = SA_RESTART;
        // A signal started as ignored (nohup, say) stays ignored.
        for (int sig : { SIGTERM, SIGINT, SIGHUP }) {
            struct sigaction old {};
            if (::sigaction(sig, nullptr, &old) == 0 && old.sa_handler == SIG_IGN)
                continue;
            ::sigaction(sig, &sa, nullptr);
        }
    }
    return app;
}

// Whether the desktop's tray is there now. Asked again while waiting at
// login, since the tray can come up after the apps that start with it.
int lantern_link_tray_available()
{
    return QSystemTrayIcon::isSystemTrayAvailable() ? 1 : 0;
}

// Whether the window loaded. A missing part of Qt (QtQuick Controls, say)
// leaves the engine with nothing to show, and the app must then stop and
// say so rather than run with no window.
int lantern_link_engine_loaded(const void* engine)
{
    const auto* e = static_cast<const QQmlApplicationEngine*>(engine);
    return e && !e->rootObjects().isEmpty() ? 1 : 0;
}

int lantern_link_app_exec(void* app)
{
    return static_cast<QApplication*>(app)->exec();
}

}
