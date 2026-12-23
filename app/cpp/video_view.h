// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
// The part of a window that shows a paired PC's video (see video_view.cpp).
#pragma once

#include <QtCore/QTimer>
#include <QtGui/QImage>
#include <QtQuick/QQuickItem>

class LanternVideoView : public QQuickItem {
    Q_OBJECT
    // The paired PC's id, as the rest of the window knows it.
    Q_PROPERTY(QString pc READ pc WRITE setPc NOTIFY pcChanged)
    // The size of the picture now, 0 before the first one.
    Q_PROPERTY(int pictureWidth READ pictureWidth NOTIFY pictureChanged)
    Q_PROPERTY(int pictureHeight READ pictureHeight NOTIFY pictureChanged)
public:
    explicit LanternVideoView(QQuickItem *parent = nullptr);
    QString pc() const { return m_pc; }
    void setPc(const QString &pc);
    int pictureWidth() const { return m_size.width(); }
    int pictureHeight() const { return m_size.height(); }

Q_SIGNALS:
    void pcChanged();
    void pictureChanged();

protected:
    QSGNode *updatePaintNode(QSGNode *old, UpdatePaintNodeData *) override;

private:
    void look();
    QString m_pc;
    QTimer m_timer;
    QImage m_picture;
    quint64 m_n = 0;
    bool m_new = false;
    QSize m_size;
};
