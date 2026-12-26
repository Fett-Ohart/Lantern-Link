// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// See waiting_notice.h.
#include "waiting_notice.h"

#include <QtCore/QCoreApplication>
#include <QtDBus/QDBusConnection>
#include <QtDBus/QDBusMessage>
#include <QtDBus/QDBusPendingCall>
#include <QtDBus/QDBusPendingReply>
#include <QtGui/QGuiApplication>
#include <QtGui/QWindow>

namespace {
const QString kService = QStringLiteral("org.freedesktop.Notifications");
const QString kPath = QStringLiteral("/org/freedesktop/Notifications");
}

void LanternWaitingNotice::end(uint id)
{
    QDBusMessage m = QDBusMessage::createMethodCall(kService, kPath, kService, QStringLiteral("CloseNotification"));
    m.setArguments({ id });
    QDBusConnection::sessionBus().call(m, QDBus::NoBlock);
}

void LanternWaitingNotice::say(const QString &title, const QString &text)
{
    m_wanted = !title.isEmpty();
    m_title = title;
    m_text = text;
    if (m_asking)
        return; // shown() goes on from there
    if (!m_wanted) {
        if (m_id != 0)
            end(m_id);
        m_id = 0;
        return;
    }
    QDBusMessage m = QDBusMessage::createMethodCall(kService, kPath, kService, QStringLiteral("Notify"));
    // Urgent (2) and no end of its own (0): the desktop leaves it there.
    // Names come from other PCs, and desktops read some HTML in the text.
    const QVariantMap hints { { QStringLiteral("urgency"), QVariant::fromValue(uchar(2)) },
        { QStringLiteral("desktop-entry"), QGuiApplication::desktopFileName() } };
    m.setArguments({ QStringLiteral("Lantern Link"), m_id, QStringLiteral("io.github.fett_ohart.LanternLink"), m_title, m_text.toHtmlEscaped(),
        QStringList { QStringLiteral("default"), QStringLiteral("Open") }, hints, 0 });
    m_asking = true;
    m_title.clear();
    auto *w = new QDBusPendingCallWatcher(QDBusConnection::sessionBus().asyncCall(m), this);
    connect(w, &QDBusPendingCallWatcher::finished, this, &LanternWaitingNotice::shown);
}

void LanternWaitingNotice::shown(QDBusPendingCallWatcher *call)
{
    const QDBusPendingReply<uint> r = *call;
    call->deleteLater();
    m_asking = false;
    m_id = r.isError() ? 0 : r.value();
    // It changed meanwhile: another question, or none any more.
    if (!m_wanted || !m_title.isEmpty())
        say(m_title, m_text);
}

void LanternWaitingNotice::pressed(uint id, const QString &)
{
    if (id == 0 || id != m_id)
        return;
    m_id = 0;
    for (QWindow *w : QGuiApplication::topLevelWindows())
        if (w->property("waitingText").isValid())
            QMetaObject::invokeMethod(w, "openWaiting", Qt::QueuedConnection);
}

void LanternWaitingNotice::closed(uint id, uint)
{
    if (id == m_id)
        m_id = 0;
}

extern "C" void lantern_link_ask(const char *title_utf8, const char *text_utf8)
{
    static LanternWaitingNotice *notice = nullptr;
    if (!notice) {
        if (*title_utf8 == 0)
            return;
        notice = new LanternWaitingNotice;
        notice->setParent(qApp);
        // Nobody answers it once the program has gone.
        QObject::connect(qApp, &QCoreApplication::aboutToQuit, notice, [] { notice->say(QString(), QString()); });
        QDBusConnection bus = QDBusConnection::sessionBus();
        bus.connect(kService, kPath, kService, QStringLiteral("ActionInvoked"), notice, SLOT(pressed(uint,QString)));
        bus.connect(kService, kPath, kService, QStringLiteral("NotificationClosed"), notice, SLOT(closed(uint,uint)));
    }
    notice->say(QString::fromUtf8(title_utf8), QString::fromUtf8(text_utf8));
}
