// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// The few VA-API functions Lantern Link uses to ask a graphics card for AV1.
// The library is opened while the app runs (not linked), so the app starts
// just as well on a PC without it.
#pragma once

#include <va/va.h>
#include <va/va_drm.h>
#include <va/va_enc_av1.h>

#define LV_VA(X)                 \
  X(vaInitialize)                \
  X(vaTerminate)                 \
  X(vaSetErrorCallback)          \
  X(vaSetInfoCallback)           \
  X(vaMaxNumEntrypoints)         \
  X(vaQueryConfigEntrypoints)    \
  X(vaGetConfigAttributes)       \
  X(vaCreateConfig)              \
  X(vaDestroyConfig)             \
  X(vaCreateSurfaces)            \
  X(vaDestroySurfaces)           \
  X(vaCreateContext)             \
  X(vaDestroyContext)            \
  X(vaCreateBuffer)              \
  X(vaDestroyBuffer)             \
  X(vaMapBuffer)                 \
  X(vaUnmapBuffer)               \
  X(vaBeginPicture)              \
  X(vaRenderPicture)             \
  X(vaEndPicture)                \
  X(vaSyncSurface)               \
  X(vaMaxNumImageFormats)        \
  X(vaQueryImageFormats)         \
  X(vaCreateImage)               \
  X(vaDestroyImage)              \
  X(vaPutImage)

typedef struct {
#define X(name) __typeof__(&name) name;
  LV_VA(X)
#undef X
  __typeof__(&vaGetDisplayDRM) vaGetDisplayDRM;
  // Not in older copies of the library, so it may be missing.
  __typeof__(&vaSyncSurface2) vaSyncSurface2;
} LvVa;
