// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// Shows a paired PC's video in the window. The pictures come from the Rust
// side (src/core.rs), already unpacked and in step with the sound; this asks
// for the one that's due and hands it to the graphics card. The picture
// keeps its shape, with black around it.
//
// Also reads the JPEG pictures many cameras give, with Qt's own reader.

#include "video_view.h"

#include <QtCore/QByteArray>
#include <QtDBus/QDBusConnection>
#include <QtDBus/QDBusMessage>
#include <QtDBus/QDBusPendingCallWatcher>
#include <QtDBus/QDBusPendingReply>
#include <QtQml/qqml.h>
#include <QtQuick/QQuickWindow>
#include <QtQuick/QSGSimpleTextureNode>
#include <cstring>

extern "C" {
// src/core.rs: a picture newer than *n that's due for this PC, or null.
// Kept until given back.
void *lantern_link_picture(const char *pc, std::uint64_t *n, const std::uint8_t **pixels, std::uint32_t *w, std::uint32_t *h);
void lantern_link_picture_done(void *picture);

void lantern_link_register_video() {
    qmlRegisterType<LanternVideoView>("LanternLink.Video", 1, 0, "VideoView");
}

// Read a JPEG into four-byte pixels (blue first). Gives the size needed, or
// 0 when it can't be read; nothing is written when there isn't room.
std::size_t ll_jpeg_read(const std::uint8_t *data, std::size_t len, std::uint8_t *out, std::size_t room, std::uint32_t *w, std::uint32_t *h) {
    if (len > 32u << 20) return 0;
    QImage i = QImage::fromData(QByteArray::fromRawData(reinterpret_cast<const char *>(data), static_cast<qsizetype>(len)), "JPG");
    if (i.isNull() || i.width() > 8192 || i.height() > 8192) return 0;
    if (i.format() != QImage::Format_RGB32) i = i.convertToFormat(QImage::Format_RGB32);
    const std::size_t row = static_cast<std::size_t>(i.width()) * 4, size = row * static_cast<std::size_t>(i.height());
    *w = static_cast<std::uint32_t>(i.width());
    *h = static_cast<std::uint32_t>(i.height());
    if (size <= room)
        for (int y = 0; y < i.height(); y++) std::memcpy(out + row * static_cast<std::size_t>(y), i.constScanLine(y), row);
    return size;
}
}

LanternVideoView::LanternVideoView(QQuickItem *parent) : QQuickItem(parent) {
    setFlag(ItemHasContents);
    m_timer.setTimerType(Qt::PreciseTimer);
    m_timer.setInterval(4);
    connect(&m_timer, &QTimer::timeout, this, &LanternVideoView::look);
}

void LanternVideoView::setPc(const QString &pc) {
    if (pc == m_pc) return;
    m_pc = pc;
    m_n = 0;
    m_picture = QImage();
    m_new = true;
    if (!m_size.isEmpty()) {
        m_size = QSize(0, 0);
        Q_EMIT pictureChanged();
    }
    pc.isEmpty() ? m_timer.stop() : m_timer.start();
    Q_EMIT pcChanged();
    update();
}

namespace {
QDBusMessage saver(const char *method) {
    return QDBusMessage::createMethodCall(QStringLiteral("org.freedesktop.ScreenSaver"), QStringLiteral("/org/freedesktop/ScreenSaver"), QStringLiteral("org.freedesktop.ScreenSaver"), QString::fromLatin1(method));
}
void let_go(quint32 cookie) {
    auto m = saver("UnInhibit");
    m << cookie;
    QDBusConnection::sessionBus().asyncCall(m);
}
} // namespace

LanternVideoView::~LanternVideoView() { setAwake(false); }

// Every desktop has this; where one doesn't, nothing happens. The desktop
// also lets go by itself when the app ends.
void LanternVideoView::setAwake(bool on) {
    if (on == m_awake) return;
    m_awake = on;
    if (on) {
        auto m = saver("Inhibit");
        m << QStringLiteral("Lantern Link") << QStringLiteral("Watching video");
        // Kept by the answer, which may come after this view is gone.
        auto mine = m_cookie = std::make_shared<quint32>(0);
        auto *w = new QDBusPendingCallWatcher(QDBusConnection::sessionBus().asyncCall(m));
        std::weak_ptr<quint32> held = mine;
        connect(w, &QDBusPendingCallWatcher::finished, w, [w, held] {
            const QDBusPendingReply<quint32> r = *w;
            if (!r.isError()) {
                if (const auto c = held.lock()) *c = r.value();
                else let_go(r.value());
            }
            w->deleteLater();
        });
    } else {
        if (*m_cookie) let_go(*m_cookie);
        m_cookie = std::make_shared<quint32>(0);
    }
    Q_EMIT awakeChanged();
}

void LanternVideoView::look() {
    if (!isVisible()) return;
    const std::uint8_t *pixels = nullptr;
    std::uint32_t w = 0, h = 0;
    std::uint64_t n = m_n;
    void *p = lantern_link_picture(m_pc.toUtf8().constData(), &n, &pixels, &w, &h);
    if (!p) return;
    m_n = n;
    // The picture's memory is given back when the last user of this image is
    // done with it.
    m_picture = QImage(pixels, static_cast<int>(w), static_cast<int>(h), static_cast<qsizetype>(w) * 4, QImage::Format_RGB32, lantern_link_picture_done, p);
    m_new = true;
    const QSize size(static_cast<int>(w), static_cast<int>(h));
    if (size != m_size) {
        m_size = size;
        Q_EMIT pictureChanged();
    }
    update();
}

QSGNode *LanternVideoView::updatePaintNode(QSGNode *old, UpdatePaintNodeData *) {
    auto *node = static_cast<QSGSimpleTextureNode *>(old);
    if (m_picture.isNull() || width() <= 0 || height() <= 0) {
        delete node;
        return nullptr;
    }
    if (!node) {
        node = new QSGSimpleTextureNode;
        node->setOwnsTexture(true);
        node->setFiltering(QSGTexture::Linear);
        m_new = true;
    }
    if (m_new) {
        QSGTexture *t = window()->createTextureFromImage(m_picture, QQuickWindow::TextureIsOpaque);
        if (t) node->setTexture(t);
        m_new = false;
    }
    if (!node->texture()) {
        delete node;
        return nullptr;
    }
    const QSizeF s = QSizeF(m_picture.size()).scaled(size(), Qt::KeepAspectRatio);
    node->setRect(QRectF((width() - s.width()) / 2, (height() - s.height()) / 2, s.width(), s.height()));
    return node;
}
