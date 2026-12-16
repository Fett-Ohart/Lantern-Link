// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// The app object Lantern Link runs on.
//
// It is a QApplication (Qt Widgets), not just a QGuiApplication. KDE Plasma
// builds the tray menu out of Qt Widgets, and Qt stops the whole app at
// start-up if Widgets wasn't set up first. The window itself is all QML.
#include <QtWidgets/QApplication>
#include <QtWidgets/QSystemTrayIcon>
#include <QtGui/QSessionManager>
#include <QtCore/QString>

namespace {
// QApplication keeps a reference to argc and argv for its whole life.
int g_argc = 1;
char g_name[] = "lantern-link";
char* g_argv[] = { g_name, nullptr };
}

extern "C" {

void* lantern_link_app_new(const char* name_utf8)
{
    auto* app = new QApplication(g_argc, g_argv);
    app->setApplicationName(QString::fromUtf8(name_utf8));
    app->setDesktopFileName(QStringLiteral("lantern-link"));
    // The desktop mustn't bring Lantern Link back when it restores a
    // session: its own login entry starts it (in the tray), and a second
    // start from the session would race it.
    QObject::connect(app, &QGuiApplication::saveStateRequest, app, [](QSessionManager& m) {
        m.setRestartHint(QSessionManager::RestartNever);
    });
    QObject::connect(app, &QGuiApplication::commitDataRequest, app, [](QSessionManager& m) {
        m.setRestartHint(QSessionManager::RestartNever);
    });
    return app;
}

// Whether the desktop's tray is there now. Asked again while waiting at
// login, since the tray can come up after the apps that start with it.
int lantern_link_tray_available()
{
    return QSystemTrayIcon::isSystemTrayAvailable() ? 1 : 0;
}

int lantern_link_app_exec(void* app)
{
    return static_cast<QApplication*>(app)->exec();
}

}
