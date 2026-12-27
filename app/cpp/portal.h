// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// One request to the desktop's screen-sharing dialog (see portal.cpp).
#pragma once

#include <QtCore/QEventLoop>
#include <QtCore/QObject>
#include <QtCore/QVariantMap>
#include <QtDBus/QDBusConnection>
#include <QtDBus/QDBusMessage>

class LanternPortalCall : public QObject {
    Q_OBJECT
public:
    explicit LanternPortalCall(const QDBusConnection &bus) : m_bus(bus) {}
    // Call one of ScreenCast's methods that answer through a "request", and
    // wait for the answer. 0 it went well, 1 the person said no, else it
    // failed. `stop` is looked at while waiting.
    int run(const QString &method, QVariantList args, QVariantMap options, const volatile unsigned char *stop);
    QVariantMap results() const { return m_results; }

public Q_SLOTS:
    void answered(uint code, const QVariantMap &results);

private:
    QDBusConnection m_bus;
    QEventLoop m_loop;
    QVariantMap m_results;
    int m_code = -1;
};

// Hears when the desktop ends the session (the person pressed "Stop
// sharing" there).
class LanternPortalSession : public QObject {
    Q_OBJECT
public:
    bool ended = false;
public Q_SLOTS:
    void closed(const QVariantMap &) { ended = true; }
};
