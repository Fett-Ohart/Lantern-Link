// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// Packing AV1 on the graphics card, on Linux: through VA-API, the way in that
// Mesa (AMD RX 7000 and newer) and Intel's driver (Arc and newer) give apps.
// Written from VA-API's own documentation (its header files). src/va.rs uses
// it, behind the check that every card has to pass first (src/card.rs).
//
// One picture goes in and the same one comes out; each is built on the one
// before, or stands on its own when asked. The headers are ours
// (src/av1_head.rs), and the card's driver fills in a few values.

#include <dlfcn.h>
#include <fcntl.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "va_api.h"

// These three are av1_head's Video, Frame and Places.
typedef struct {
  uint32_t w, h;
  uint8_t level;
  bool big_blocks, filter_intra, intra_edge, palette;
  uint8_t size_bytes;
} LvVideo;

typedef struct {
  bool key;
  uint8_t order, refresh, refs[7], primary, quantizer, smooth[4], sharpness;
  bool deltas;
  uint8_t damping, strength_bits, strengths[8], color_strengths[8], filter;
  bool fine_motion, divide, few_kinds;
} LvFrame;

typedef struct {
  uint32_t size, quantizer, segments, smoothing, strengths, strengths_len, all;
} LvPlaces;

// What the card can do that changes how pictures are packed.
typedef struct {
  LvVideo video;
  uint8_t filter;
  bool divide;
} LvCan;

typedef struct {
  LvVa va;
  int fd;
  VADisplay d;
  VAEntrypoint entry;
  VAConfigID config;
  VAContextID context;
  VASurfaceID in, kept[2];
  int last;  // Which of `kept` holds the picture before.
  VAImage image;
  VABufferID coded;
  bool headers, constant, told;
  LvVideo v;
  uint32_t bps, fps;
  uint8_t *out;
  size_t len, room;
} LvCard;

static const LvVa *pretend;

// The tests' own library, in place of the PC's; null to go back.
void lv_va_use(const LvVa *va) { pretend = va; }

static bool look_up(LvVa *va) {
  if (pretend) {
    *va = *pretend;
    return true;
  }
  void *lib = dlopen("libva.so.2", RTLD_NOW | RTLD_LOCAL);
  void *drm = lib ? dlopen("libva-drm.so.2", RTLD_NOW | RTLD_LOCAL) : NULL;
  if (!drm) return false;
#define X(name)                                \
  *(void **)&va->name = dlsym(lib, #name); \
  if (!va->name) return false;
  LV_VA(X)
#undef X
  *(void **)&va->vaGetDisplayDRM = dlsym(drm, "vaGetDisplayDRM");
  *(void **)&va->vaSyncSurface2 = dlsym(lib, "vaSyncSurface2");
  return va->vaGetDisplayDRM != NULL;
}

// Free everything, whatever there is of it by now.
void lv_va_free(LvCard *c) {
  if (!c) return;
  if (c->d) {
    if (c->coded != VA_INVALID_ID) c->va.vaDestroyBuffer(c->d, c->coded);
    if (c->image.image_id != VA_INVALID_ID) c->va.vaDestroyImage(c->d, c->image.image_id);
    if (c->context != VA_INVALID_ID) c->va.vaDestroyContext(c->d, c->context);
    if (c->in != VA_INVALID_ID) c->va.vaDestroySurfaces(c->d, &c->in, 1);
    if (c->kept[0] != VA_INVALID_ID) c->va.vaDestroySurfaces(c->d, c->kept, 2);
    if (c->config != VA_INVALID_ID) c->va.vaDestroyConfig(c->d, c->config);
    c->va.vaTerminate(c->d);
  }
  if (c->fd >= 0) close(c->fd);
  free(c->out);
  free(c);
}

// Open one graphics card and see whether it packs AV1. Null when not.
static LvCard *open_one(const LvVa *va, int number) {
  LvCard *c = calloc(1, sizeof *c);
  if (!c) return NULL;
  c->va = *va;
  c->fd = -1;
  c->config = c->context = c->in = c->kept[0] = c->kept[1] = c->coded = c->image.image_id = VA_INVALID_ID;
  if (!pretend) {
    char name[32];
    snprintf(name, sizeof name, "/dev/dri/renderD%d", number);
    c->fd = open(name, O_RDWR | O_CLOEXEC);
    if (c->fd < 0) {
      free(c);
      return NULL;
    }
  }
  int major, minor, n = 0;
  VAEntrypoint *all = NULL;
  c->d = c->va.vaGetDisplayDRM(c->fd);
  if (!c->d) goto no;
  // What it can't do is for Report a problem, not for a terminal.
  c->va.vaSetErrorCallback(c->d, NULL, NULL);
  c->va.vaSetInfoCallback(c->d, NULL, NULL);
  if (c->va.vaInitialize(c->d, &major, &minor) != VA_STATUS_SUCCESS) goto no;
  n = c->va.vaMaxNumEntrypoints(c->d);
  all = n > 0 ? calloc(n, sizeof *all) : NULL;
  if (!all || c->va.vaQueryConfigEntrypoints(c->d, VAProfileAV1Profile0, all, &n) != VA_STATUS_SUCCESS) goto no;
  bool found = false;
  for (int i = 0; i < n; i++) {
    if (all[i] != VAEntrypointEncSlice && all[i] != VAEntrypointEncSliceLP) continue;
    if (!found || all[i] == VAEntrypointEncSlice) c->entry = all[i];
    found = true;
  }
  if (!found) goto no;
  free(all);
  return c;
no:
  free(all);
  lv_va_free(c);
  return NULL;
}

// The first card here that packs AV1.
static LvCard *open_any(void) {
  LvVa va;
  memset(&va, 0, sizeof va);
  if (!look_up(&va)) return NULL;
  for (int number = 128; number < 136; number++) {
    LvCard *c = open_one(&va, number);
    if (c) return c;
    if (pretend) break;
  }
  return NULL;
}

int lv_va_there(void) {
  LvCard *c = open_any();
  const int there = c != NULL;
  lv_va_free(c);
  return there;
}

// Look at what it can do. A plain reason when it doesn't suit.
static const char *look(LvCard *c, bool text, LvCan *can, uint32_t *speed_kind) {
  VAConfigAttrib a[] = {{.type = VAConfigAttribRTFormat},     {.type = VAConfigAttribRateControl},
                        {.type = VAConfigAttribEncPackedHeaders}, {.type = VAConfigAttribEncAV1},
                        {.type = VAConfigAttribEncAV1Ext1},   {.type = VAConfigAttribEncAV1Ext2},
                        {.type = VAConfigAttribMaxPictureWidth}, {.type = VAConfigAttribMaxPictureHeight}};
  const int n = sizeof a / sizeof *a;
  for (int i = 0; i < n; i++) a[i].value = VA_ATTRIB_NOT_SUPPORTED;
  if (c->va.vaGetConfigAttributes(c->d, VAProfileAV1Profile0, c->entry, a, n) != VA_STATUS_SUCCESS) return "the graphics card's driver didn't say what it can do";
#define HAS(i) (a[i].value != VA_ATTRIB_NOT_SUPPORTED)
  if (!HAS(0) || !(a[0].value & VA_RT_FORMAT_YUV420)) return "the graphics card takes other kinds of picture";
  if ((HAS(6) && a[6].value && a[6].value < c->v.w) || (HAS(7) && a[7].value && a[7].value < c->v.h)) return "the picture is too big for the graphics card";
  // Constant is best for live video: no sudden bursts.
  if (HAS(1) && (a[1].value & VA_RC_CBR)) *speed_kind = VA_RC_CBR;
  else if (HAS(1) && (a[1].value & VA_RC_VBR)) *speed_kind = VA_RC_VBR;
  else return "the graphics card can't keep to a speed";
  const uint32_t both = VA_ENC_PACKED_HEADER_SEQUENCE | VA_ENC_PACKED_HEADER_PICTURE;
  c->headers = HAS(2) && (a[2].value & both) == both;
  can->video.size_bytes = 4;
  can->divide = true;
  if (HAS(3)) {
    VAConfigAttribValEncAV1 t = {.value = a[3].value};
    if (t.bits.support_interintra_compound == VA_FEATURE_REQUIRED || t.bits.support_masked_compound == VA_FEATURE_REQUIRED ||
        t.bits.support_warped_motion == VA_FEATURE_REQUIRED || t.bits.support_dual_filter == VA_FEATURE_REQUIRED ||
        t.bits.support_jnt_comp == VA_FEATURE_REQUIRED || t.bits.support_ref_frame_mvs == VA_FEATURE_REQUIRED ||
        t.bits.support_superres == VA_FEATURE_REQUIRED || t.bits.support_restoration == VA_FEATURE_REQUIRED ||
        t.bits.support_allow_intrabc == VA_FEATURE_REQUIRED)
      return "the graphics card packs a kind of AV1 that Lantern Link doesn't make";
    can->video.big_blocks = t.bits.support_128x128_superblock == VA_FEATURE_REQUIRED;
    can->video.filter_intra = t.bits.support_filter_intra != VA_FEATURE_NOT_SUPPORTED;
    can->video.intra_edge = t.bits.support_intra_edge_filter != VA_FEATURE_NOT_SUPPORTED;
    can->video.palette = t.bits.support_palette_mode == VA_FEATURE_REQUIRED || (text && t.bits.support_palette_mode != VA_FEATURE_NOT_SUPPORTED);
  }
  if (HAS(4)) {
    VAConfigAttribValEncAV1Ext1 t = {.value = a[4].value};
    while (can->filter < 4 && !(t.bits.interpolation_filter >> can->filter & 1)) can->filter++;
    if (!(t.bits.interpolation_filter >> can->filter & 1)) can->filter = 0;
  }
  if (HAS(5)) {
    VAConfigAttribValEncAV1Ext2 t = {.value = a[5].value};
    can->video.size_bytes = t.bits.obu_size_bytes_minus1 + 1;
    can->divide = t.bits.tx_mode_support & 4;
    if (!(t.bits.tx_mode_support & 6)) return "the graphics card packs a kind of AV1 that Lantern Link doesn't make";
  }
#undef HAS
  return NULL;
}

static const char *set_up(LvCard *c, uint32_t speed_kind) {
  VAConfigAttrib want[3] = {{VAConfigAttribRTFormat, VA_RT_FORMAT_YUV420},
                            {VAConfigAttribRateControl, speed_kind},
                            {VAConfigAttribEncPackedHeaders, VA_ENC_PACKED_HEADER_SEQUENCE | VA_ENC_PACKED_HEADER_PICTURE}};
  if (c->va.vaCreateConfig(c->d, VAProfileAV1Profile0, c->entry, want, c->headers ? 3 : 2, &c->config) != VA_STATUS_SUCCESS) {
    c->config = VA_INVALID_ID;
    return "the graphics card's encoder didn't start";
  }
  VASurfaceAttrib nv12 = {.type = VASurfaceAttribPixelFormat, .flags = VA_SURFACE_ATTRIB_SETTABLE, .value = {.type = VAGenericValueTypeInteger}};
  nv12.value.value.i = VA_FOURCC_NV12;
  if (c->va.vaCreateSurfaces(c->d, VA_RT_FORMAT_YUV420, c->v.w, c->v.h, &c->in, 1, &nv12, 1) != VA_STATUS_SUCCESS) {
    c->in = VA_INVALID_ID;
    return "the graphics card has no room for a picture";
  }
  if (c->va.vaCreateSurfaces(c->d, VA_RT_FORMAT_YUV420, c->v.w, c->v.h, c->kept, 2, &nv12, 1) != VA_STATUS_SUCCESS) {
    c->kept[0] = VA_INVALID_ID;
    return "the graphics card has no room for a picture";
  }
  VASurfaceID all[3] = {c->in, c->kept[0], c->kept[1]};
  if (c->va.vaCreateContext(c->d, c->config, c->v.w, c->v.h, VA_PROGRESSIVE, all, 3, &c->context) != VA_STATUS_SUCCESS) {
    c->context = VA_INVALID_ID;
    return "the graphics card's encoder didn't start";
  }
  int n = c->va.vaMaxNumImageFormats(c->d);
  VAImageFormat *f = n > 0 ? calloc(n, sizeof *f) : NULL;
  bool made = false;
  if (f && c->va.vaQueryImageFormats(c->d, f, &n) == VA_STATUS_SUCCESS)
    for (int i = 0; i < n && !made; i++)
      made = f[i].fourcc == VA_FOURCC_NV12 && c->va.vaCreateImage(c->d, &f[i], c->v.w, c->v.h, &c->image) == VA_STATUS_SUCCESS;
  free(f);
  if (!made) {
    c->image.image_id = VA_INVALID_ID;
    return "the graphics card takes other kinds of picture";
  }
  // Never bigger than the picture itself, with something to spare.
  const uint32_t room = c->v.w * c->v.h * 3 / 2 + 65536;
  if (c->va.vaCreateBuffer(c->d, c->context, VAEncCodedBufferType, room, 1, NULL, &c->coded) != VA_STATUS_SUCCESS) {
    c->coded = VA_INVALID_ID;
    return "the graphics card has no room for a picture";
  }
  return NULL;
}

// A card ready to pack w x h pictures, or null with the reason in `why`.
LvCard *lv_va_new(uint32_t w, uint32_t h, uint32_t fps, uint32_t bps, bool text, LvCan *can, char *why, size_t why_room) {
  LvCard *c = open_any();
  if (!c) {
    snprintf(why, why_room, "no graphics card here packs AV1");
    return NULL;
  }
  memset(can, 0, sizeof *can);
  can->video.w = c->v.w = w;
  can->video.h = c->v.h = h;
  c->fps = fps ? fps : 1;
  c->bps = bps;
  uint32_t speed_kind = 0;
  const char *bad = look(c, text, can, &speed_kind);
  c->constant = speed_kind == VA_RC_CBR;
  if (!bad) bad = set_up(c, speed_kind);
  if (bad) {
    snprintf(why, why_room, "%s", bad);
    lv_va_free(c);
    return NULL;
  }
  return c;
}

// The caller may have settled on a level by now.
void lv_va_video(LvCard *c, const LvVideo *v) { c->v = *v; }

void lv_va_speed(LvCard *c, uint32_t bps, uint32_t fps) {
  c->bps = bps;
  if (fps) c->fps = fps;
  c->told = false;
}

static bool put(LvCard *c, const uint8_t *y, const uint8_t *u, const uint8_t *v) {
  uint8_t *to = NULL;
  const VAImage *m = &c->image;
  if (c->va.vaMapBuffer(c->d, m->buf, (void **)&to) != VA_STATUS_SUCCESS || !to) return false;
  for (uint32_t i = 0; i < c->v.h; i++) memcpy(to + m->offsets[0] + (size_t)i * m->pitches[0], y + (size_t)i * c->v.w, c->v.w);
  for (uint32_t i = 0; i < c->v.h / 2; i++) {
    uint8_t *line = to + m->offsets[1] + (size_t)i * m->pitches[1];
    const uint8_t *a = u + (size_t)i * (c->v.w / 2), *b = v + (size_t)i * (c->v.w / 2);
    for (uint32_t x = 0; x < c->v.w / 2; x++) {
      line[2 * x] = a[x];
      line[2 * x + 1] = b[x];
    }
  }
  if (c->va.vaUnmapBuffer(c->d, m->buf) != VA_STATUS_SUCCESS) return false;
  return c->va.vaPutImage(c->d, c->in, m->image_id, 0, 0, c->v.w, c->v.h, 0, 0, c->v.w, c->v.h) == VA_STATUS_SUCCESS;
}

// What goes to the card for one picture.
typedef struct {
  VABufferID id[16];
  int n;
  bool ok;
} Parts;

static void add(LvCard *c, Parts *p, VABufferType type, const void *data, size_t len) {
  if (!p->ok) return;
  p->ok = p->n < 16 && c->va.vaCreateBuffer(c->d, c->context, type, len, 1, (void *)data, &p->id[p->n]) == VA_STATUS_SUCCESS;
  if (p->ok) p->n++;
}

static void add_misc(LvCard *c, Parts *p, VAEncMiscParameterType type, const void *data, size_t len) {
  uint32_t room[64] = {0};
  VAEncMiscParameterBuffer *m = (VAEncMiscParameterBuffer *)room;
  if (sizeof *m + len > sizeof room) {
    p->ok = false;
    return;
  }
  m->type = type;
  memcpy(m->data, data, len);
  add(c, p, VAEncMiscParameterBufferType, room, sizeof *m + len);
}

static void add_header(LvCard *c, Parts *p, uint32_t type, const uint8_t *data, size_t len, uint32_t bits) {
  const VAEncPackedHeaderParameterBuffer h = {.type = type, .bit_length = bits, .has_emulation_bytes = 0};
  add(c, p, VAEncPackedHeaderParameterBufferType, &h, sizeof h);
  add(c, p, VAEncPackedHeaderDataBufferType, data, len);
}

static void add_sequence(LvCard *c, Parts *p) {
  VAEncSequenceParameterBufferAV1 s;
  memset(&s, 0, sizeof s);
  s.seq_level_idx = c->v.level;
  // Only when asked, which nobody can know before. (Some drivers keep 16
  // bits of it.)
  s.intra_period = 65535;
  s.ip_period = 1;
  s.bits_per_second = c->bps;
  s.seq_fields.bits.use_128x128_superblock = c->v.big_blocks;
  s.seq_fields.bits.enable_filter_intra = c->v.filter_intra;
  s.seq_fields.bits.enable_intra_edge_filter = c->v.intra_edge;
  s.seq_fields.bits.enable_order_hint = 1;
  s.seq_fields.bits.enable_cdef = 1;
  s.seq_fields.bits.subsampling_x = 1;
  s.seq_fields.bits.subsampling_y = 1;
  s.order_hint_bits_minus_1 = 7;
  add(c, p, VAEncSequenceParameterBufferType, &s, sizeof s);
}

static void add_speed(LvCard *c, Parts *p) {
  // Half a second at most is evened out: more would be delay.
  const VAEncMiscParameterHRD h = {.buffer_size = c->bps / 2, .initial_buffer_fullness = c->bps / 8 * 3};
  add_misc(c, p, VAEncMiscParameterTypeHRD, &h, sizeof h);
  VAEncMiscParameterRateControl r;
  memset(&r, 0, sizeof r);
  r.bits_per_second = c->bps;
  r.target_percentage = c->constant ? 100 : 90;
  r.window_size = 500;
  r.rc_flags.bits.disable_frame_skip = 1;
  // A still screen needn't take the whole speed.
  r.rc_flags.bits.disable_bit_stuffing = 1;
  add_misc(c, p, VAEncMiscParameterTypeRateControl, &r, sizeof r);
  VAEncMiscParameterFrameRate f;
  memset(&f, 0, sizeof f);
  f.framerate = c->fps;
  add_misc(c, p, VAEncMiscParameterTypeFrameRate, &f, sizeof f);
}

static void add_picture(LvCard *c, Parts *p, const LvFrame *f, const LvPlaces *at, size_t before, VASurfaceID to, VASurfaceID from) {
  VAEncPictureParameterBufferAV1 q;
  memset(&q, 0, sizeof q);
  q.frame_width_minus_1 = c->v.w - 1;
  q.frame_height_minus_1 = c->v.h - 1;
  q.reconstructed_frame = to;
  q.coded_buf = c->coded;
  for (int i = 0; i < 8; i++) q.reference_frames[i] = f->key ? VA_INVALID_SURFACE : from;
  memcpy(q.ref_frame_idx, f->refs, sizeof f->refs);
  q.primary_ref_frame = f->primary;
  q.order_hint = f->order;
  q.refresh_frame_flags = f->refresh;
  if (!f->key) q.ref_frame_ctrl_l0.fields.search_idx0 = 1;
  q.picture_flags.bits.frame_type = f->key ? 0 : 1;
  q.picture_flags.bits.allow_high_precision_mv = f->fine_motion;
  q.picture_flags.bits.reduced_tx_set = f->few_kinds;
  q.picture_flags.bits.palette_mode_enable = c->v.palette;
  q.filter_level[0] = f->smooth[0];
  q.filter_level[1] = f->smooth[1];
  q.filter_level_u = f->smooth[2];
  q.filter_level_v = f->smooth[3];
  q.loop_filter_flags.bits.sharpness_level = f->sharpness;
  q.loop_filter_flags.bits.mode_ref_delta_enabled = f->deltas;
  if (f->deltas) {
    // The usual ones: what the header stands for without saying any.
    q.ref_deltas[0] = 1;
    q.ref_deltas[4] = q.ref_deltas[6] = q.ref_deltas[7] = -1;
  }
  q.interpolation_filter = f->filter;
  q.base_qindex = f->quantizer;
  q.min_base_qindex = 1;
  q.max_base_qindex = 255;
  q.mode_control_flags.bits.tx_mode = f->divide ? 2 : 1;
  q.tile_cols = q.tile_rows = 1;
  const uint32_t side = c->v.big_blocks ? 128 : 64;
  q.width_in_sbs_minus_1[0] = (c->v.w + side - 1) / side - 1;
  q.height_in_sbs_minus_1[0] = (c->v.h + side - 1) / side - 1;
  q.cdef_damping_minus_3 = f->damping - 3;
  q.cdef_bits = f->strength_bits;
  memcpy(q.cdef_y_strengths, f->strengths, sizeof f->strengths);
  memcpy(q.cdef_uv_strengths, f->color_strengths, sizeof f->color_strengths);
  q.bit_offset_qindex = at->quantizer;
  q.bit_offset_segmentation = at->segments;
  q.bit_offset_loopfilter_params = at->smoothing;
  q.bit_offset_cdef_params = at->strengths;
  q.size_in_bits_cdef_params = at->strengths_len;
  // Counted from the first header sent with this picture, as Intel's driver
  // does; the ones in bits are from this header's own start.
  q.byte_offset_frame_hdr_obu_size = before + at->size;
  q.size_in_bits_frame_hdr_obu = at->all;
  q.tile_group_obu_hdr_info.bits.obu_has_size_field = 1;
  add(c, p, VAEncPictureParameterBufferType, &q, sizeof q);
}

// What came out, copied to c->out.
static bool collect(LvCard *c) {
  VACodedBufferSegment *s = NULL;
  c->len = 0;
  if (c->va.vaMapBuffer(c->d, c->coded, (void **)&s) != VA_STATUS_SUCCESS) return false;
  bool ok = true;
  for (; s && ok; s = s->next) {
    ok = !(s->status & (VA_CODED_BUF_STATUS_SLICE_OVERFLOW_MASK | VA_CODED_BUF_STATUS_BAD_BITSTREAM)) && s->buf && s->size < 64u << 20;
    if (ok && c->len + s->size > c->room) {
      const size_t room = (c->len + s->size) * 2;
      uint8_t *more = realloc(c->out, room);
      ok = more != NULL;
      if (more) {
        c->out = more;
        c->room = room;
      }
    }
    if (!ok) break;
    memcpy(c->out + c->len, s->buf, s->size);
    c->len += s->size;
  }
  c->va.vaUnmapBuffer(c->d, c->coded);
  return ok && c->len > 0;
}

// Pack one picture. Bytes at *out until the next call; 0 when it couldn't.
size_t lv_va_pack(LvCard *c, const uint8_t *y, const uint8_t *u, const uint8_t *v, const LvFrame *f, const uint8_t *seq, size_t seq_len, const uint8_t *head,
                  size_t head_len, const LvPlaces *at, const uint8_t **out) {
  if (!put(c, y, u, v)) return 0;
  const int to = 1 - c->last;
  Parts p = {.ok = true};
  if (f->key) add_sequence(c, &p);
  if (f->key || !c->told) add_speed(c, &p);
  if (f->key && c->headers) add_header(c, &p, VAEncPackedHeaderAV1_SPS, seq, seq_len, seq_len * 8);
  add_picture(c, &p, f, at, f->key && c->headers ? seq_len : 0, c->kept[to], c->kept[c->last]);
  if (c->headers) add_header(c, &p, VAEncPackedHeaderAV1_PPS, head, head_len, at->all);
  const VAEncTileGroupBufferAV1 tile = {0};
  add(c, &p, VAEncSliceParameterBufferType, &tile, sizeof tile);
  bool ok = p.ok && c->va.vaBeginPicture(c->d, c->context, c->in) == VA_STATUS_SUCCESS;
  if (ok) {
    ok = c->va.vaRenderPicture(c->d, c->context, p.id, p.n) == VA_STATUS_SUCCESS;
    // Ended whatever happened, or the next one couldn't begin.
    ok = c->va.vaEndPicture(c->d, c->context) == VA_STATUS_SUCCESS && ok;
  }
  for (int i = 0; i < p.n; i++) c->va.vaDestroyBuffer(c->d, p.id[i]);
  if (!ok) return 0;
  c->told = true;
  // Half a second is ages for one picture: a card that hangs is given up.
  VAStatus done = VA_STATUS_ERROR_UNIMPLEMENTED;
  if (c->va.vaSyncSurface2) done = c->va.vaSyncSurface2(c->d, c->in, 500000000);
  // The driver may not have that, even when the library does.
  if (done == VA_STATUS_ERROR_UNIMPLEMENTED) done = c->va.vaSyncSurface(c->d, c->in);
  if (done != VA_STATUS_SUCCESS || !collect(c)) return 0;
  c->last = to;
  *out = c->out;
  return c->len;
}
