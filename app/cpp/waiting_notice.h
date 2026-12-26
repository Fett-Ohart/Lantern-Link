// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// A question the person has to answer, as a desktop message that stays until
// it's answered or put away. Pressing it opens the window on the question.
#pragma once

#include <QtCore/QObject>
#include <QtCore/QString>
#include <QtDBus/QDBusPendingCallWatcher>

class LanternWaitingNotice : public QObject {
    Q_OBJECT
public:
    // Show this one, instead of the last. Nothing with an empty title.
    void say(const QString &title, const QString &text);

public Q_SLOTS:
    void pressed(uint id, const QString &what);
    void closed(uint id, uint why);
    void shown(QDBusPendingCallWatcher *call);

private:
    void end(uint id);
    uint m_id = 0;
    bool m_asking = false; // sent, and the desktop hasn't said its number yet
    bool m_wanted = false;
    QString m_title, m_text;
};
