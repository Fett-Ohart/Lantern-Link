// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// The few calls Lantern Link makes into dav1d (crates/dav1d), as plain
// functions, so the Rust side doesn't need to know dav1d's structs.
// src/av1.rs is the only caller.

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "dav1d/dav1d.h"

void *ld_new(int threads, unsigned max_pixels) {
  Dav1dSettings s;
  Dav1dContext *c = NULL;
  dav1d_default_settings(&s);
  s.n_threads = threads;
  // One picture in, one out: no waiting for more to come.
  s.max_frame_delay = 1;
  s.all_layers = 0;
  s.frame_size_limit = max_pixels;
  s.logger.callback = NULL;
  return dav1d_open(&c, &s) == 0 ? c : NULL;
}

void ld_free(void *h) {
  Dav1dContext *c = h;
  if (c) dav1d_close(&c);
}

// One packed picture. 0: taken; -1: damaged, or more than fits.
int ld_give(void *h, const uint8_t *data, size_t len) {
  Dav1dData d = {0};
  uint8_t *to = dav1d_data_create(&d, len);
  if (!to) return -1;
  memcpy(to, data, len);
  const int r = dav1d_send_data(h, &d);
  // What it didn't take.
  if (d.sz > 0) dav1d_data_unref(&d);
  return r == 0 ? 0 : -1;
}

static void rows(uint8_t *to, int w, int h, const uint8_t *from, ptrdiff_t stride) {
  for (int y = 0; y < h; y++) memcpy(to + (size_t)y * w, from + y * stride, w);
}

// Forget all of it: after an error it may hold data that would be in the way
// of the next picture.
void ld_forget(void *h) { dav1d_flush(h); }

// The top left part of the next picture. y has room for w x h bytes, u and v
// for a quarter of that. 1: there it is; 0: none yet; -1: damaged, or not
// the kind Lantern Link makes.
int ld_picture(void *h, int w, int height, uint8_t *y, uint8_t *u, uint8_t *v) {
  Dav1dPicture p = {0};
  const int r = dav1d_get_picture(h, &p);
  if (r == DAV1D_ERR(EAGAIN)) return 0;
  if (r != 0) return -1;
  const int fits = p.p.w >= w && p.p.h >= height && p.p.layout == DAV1D_PIXEL_LAYOUT_I420 && p.p.bpc == 8;
  if (fits) {
    rows(y, w, height, p.data[0], p.stride[0]);
    rows(u, w / 2, height / 2, p.data[1], p.stride[1]);
    rows(v, w / 2, height / 2, p.data[2], p.stride[1]);
  }
  dav1d_picture_unref(&p);
  return fits ? 1 : -1;
}
