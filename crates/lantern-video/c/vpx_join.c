// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// The few calls Lantern Link makes into libvpx (crates/libvpx), as plain
// functions, so the Rust side doesn't need to know libvpx's structs.
// src/vp9.rs is the only caller.

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "vpx/vp8cx.h"
#include "vpx/vp8dx.h"
#include "vpx/vpx_decoder.h"
#include "vpx/vpx_encoder.h"

typedef struct {
  vpx_codec_ctx_t ctx;
  vpx_codec_enc_cfg_t cfg;
  int64_t pts;
} LvEnc;

static void set_speed(LvEnc *e, uint32_t bps, uint32_t fps) {
  e->cfg.rc_target_bitrate = bps / 1000 ? bps / 1000 : 1;
  e->cfg.g_timebase.num = 1;
  e->cfg.g_timebase.den = (int)fps;
}

void lv_enc_free(LvEnc *e) {
  if (!e) return;
  vpx_codec_destroy(&e->ctx);
  free(e);
}

// speed: 5 (best) to 9 (quickest). text: 1 for a desktop with text, 0 for
// games, films and cameras.
LvEnc *lv_enc_new(uint32_t w, uint32_t h, uint32_t fps, uint32_t bps, int threads, int speed, int text) {
  LvEnc *e = calloc(1, sizeof *e);
  if (!e) return NULL;
  if (vpx_codec_enc_config_default(vpx_codec_vp9_cx(), &e->cfg, 0) != VPX_CODEC_OK) {
    free(e);
    return NULL;
  }
  e->cfg.g_w = w;
  e->cfg.g_h = h;
  e->cfg.g_threads = (unsigned)threads;
  // Live: no looking ahead, a steady speed, key frames only when asked.
  e->cfg.g_lag_in_frames = 0;
  e->cfg.g_pass = VPX_RC_ONE_PASS;
  e->cfg.g_error_resilient = 0;
  e->cfg.rc_end_usage = VPX_CBR;
  e->cfg.rc_min_quantizer = 2;
  e->cfg.rc_max_quantizer = 56;
  e->cfg.rc_undershoot_pct = 50;
  e->cfg.rc_overshoot_pct = 50;
  e->cfg.rc_buf_initial_sz = 300;
  e->cfg.rc_buf_optimal_sz = 400;
  e->cfg.rc_buf_sz = 600;
  e->cfg.rc_dropframe_thresh = 0;
  e->cfg.kf_mode = VPX_KF_DISABLED;
  set_speed(e, bps, fps);
  if (vpx_codec_enc_init(&e->ctx, vpx_codec_vp9_cx(), &e->cfg, 0) != VPX_CODEC_OK) {
    free(e);
    return NULL;
  }
  int columns = 0;
  while (columns < 6 && (w >> (columns + 1)) >= 256 && (1 << columns) < threads) columns++;
  int ok = vpx_codec_control(&e->ctx, VP8E_SET_CPUUSED, speed) == VPX_CODEC_OK;
  ok &= vpx_codec_control(&e->ctx, VP9E_SET_TILE_COLUMNS, columns) == VPX_CODEC_OK;
  ok &= vpx_codec_control(&e->ctx, VP9E_SET_ROW_MT, 1) == VPX_CODEC_OK;
  ok &= vpx_codec_control(&e->ctx, VP9E_SET_AQ_MODE, 3) == VPX_CODEC_OK;
  ok &= vpx_codec_control(&e->ctx, VP9E_SET_FRAME_PARALLEL_DECODING, 0) == VPX_CODEC_OK;
  ok &= vpx_codec_control(&e->ctx, VP8E_SET_MAX_INTRA_BITRATE_PCT, 700u) == VPX_CODEC_OK;
  ok &= vpx_codec_control(&e->ctx, VP9E_SET_TUNE_CONTENT, text ? VP9E_CONTENT_SCREEN : VP9E_CONTENT_DEFAULT) == VPX_CODEC_OK;
  ok &= vpx_codec_control(&e->ctx, VP9E_SET_COLOR_SPACE, VPX_CS_BT_709) == VPX_CODEC_OK;
  ok &= vpx_codec_control(&e->ctx, VP9E_SET_COLOR_RANGE, VPX_CR_STUDIO_RANGE) == VPX_CODEC_OK;
  if (!ok) {
    lv_enc_free(e);
    return NULL;
  }
  return e;
}

int lv_enc_speed(LvEnc *e, uint32_t bps, uint32_t fps) {
  set_speed(e, bps, fps);
  return vpx_codec_enc_config_set(&e->ctx, &e->cfg) == VPX_CODEC_OK;
}

// Pack one picture. `ticks` is how many frame times since the last one.
// Gives the size of the packed picture (0 on failure); *out stays valid
// until the next call.
size_t lv_enc_frame(LvEnc *e, const uint8_t *y, const uint8_t *u, const uint8_t *v, uint32_t ticks, int want_key, const uint8_t **out, int *is_key) {
  vpx_image_t img;
  unsigned w = e->cfg.g_w, h = e->cfg.g_h;
  if (!vpx_img_wrap(&img, VPX_IMG_FMT_I420, w, h, 1, (uint8_t *)y)) return 0;
  img.planes[VPX_PLANE_Y] = (uint8_t *)y;
  img.planes[VPX_PLANE_U] = (uint8_t *)u;
  img.planes[VPX_PLANE_V] = (uint8_t *)v;
  img.stride[VPX_PLANE_Y] = (int)w;
  img.stride[VPX_PLANE_U] = img.stride[VPX_PLANE_V] = (int)((w + 1) / 2);
  img.cs = VPX_CS_BT_709;
  img.range = VPX_CR_STUDIO_RANGE;
  if (ticks == 0) ticks = 1;
  e->pts += ticks;
  if (vpx_codec_encode(&e->ctx, &img, e->pts, 1, want_key ? VPX_EFLAG_FORCE_KF : 0, VPX_DL_REALTIME) != VPX_CODEC_OK) return 0;
  vpx_codec_iter_t it = NULL;
  const vpx_codec_cx_pkt_t *p;
  while ((p = vpx_codec_get_cx_data(&e->ctx, &it))) {
    if (p->kind != VPX_CODEC_CX_FRAME_PKT) continue;
    *out = p->data.frame.buf;
    *is_key = (p->data.frame.flags & VPX_FRAME_IS_KEY) != 0;
    return p->data.frame.sz;
  }
  return 0;
}

typedef struct {
  vpx_codec_ctx_t ctx;
} LvDec;

LvDec *lv_dec_new(int threads) {
  LvDec *d = calloc(1, sizeof *d);
  if (!d) return NULL;
  vpx_codec_dec_cfg_t cfg = {(unsigned)threads, 0, 0};
  if (vpx_codec_dec_init(&d->ctx, vpx_codec_vp9_dx(), &cfg, 0) != VPX_CODEC_OK) {
    free(d);
    return NULL;
  }
  vpx_codec_control(&d->ctx, VP9D_SET_ROW_MT, 1);
  return d;
}

void lv_dec_free(LvDec *d) {
  if (!d) return;
  vpx_codec_destroy(&d->ctx);
  free(d);
}

// Read a packed picture's size without unpacking it. 0 if it isn't one.
int lv_dec_peek(const uint8_t *data, size_t len, uint32_t *w, uint32_t *h, int *is_key) {
  vpx_codec_stream_info_t si;
  memset(&si, 0, sizeof si);
  si.sz = sizeof si;
  if (vpx_codec_peek_stream_info(vpx_codec_vp9_dx(), data, (unsigned)len, &si) != VPX_CODEC_OK) return 0;
  *w = si.w;
  *h = si.h;
  *is_key = si.is_kf;
  return 1;
}

// Unpack one picture. 1 with the picture's planes, 0 when there's nothing to
// show, -1 when it's damaged. The planes stay valid until the next call.
int lv_dec_frame(LvDec *d, const uint8_t *data, size_t len, const uint8_t *planes[3], int strides[3], uint32_t *w, uint32_t *h) {
  if (vpx_codec_decode(&d->ctx, data, (unsigned)len, NULL, 0) != VPX_CODEC_OK) return -1;
  vpx_codec_iter_t it = NULL;
  vpx_image_t *img, *last = NULL;
  while ((img = vpx_codec_get_frame(&d->ctx, &it))) last = img;
  if (!last) return 0;
  // Only the one kind of picture Lantern Link makes.
  if (last->fmt != VPX_IMG_FMT_I420) return -1;
  for (int i = 0; i < 3; i++) {
    planes[i] = last->planes[i];
    strides[i] = last->stride[i];
  }
  *w = last->d_w;
  *h = last->d_h;
  return 1;
}
