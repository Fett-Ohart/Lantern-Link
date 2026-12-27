// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//
// A pretend VA-API with a pretend graphics card, for the tests of
// c/va_card.c. It's strict: whatever breaks VA-API's rules, or doesn't agree
// with the packed headers, is remembered for lv_pretend_said(). What it
// "packs" comes from a stream that libaom made (see src/av1_head.rs), and
// it writes its values over the header's the way a real driver does.

#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "va_api.h"

void lv_va_use(const LvVa *va);

enum { NO_CARD = 1, FIXED_ONLY = 2, SMALL = 4, REFUSES = 8, HANGS = 16, DAMAGED = 32, VARIES = 64, LOW_POWER = 128, OWN_HEADERS = 256, STRANGE = 512 };

static int how, alive, next_frame;
static char said[300];
static uint32_t speed;
static const uint8_t *clip;
static size_t clip_len;

static void say(const char *f, ...) {
  if (said[0]) return;
  va_list a;
  va_start(a, f);
  vsnprintf(said, sizeof said, f, a);
  va_end(a);
}
#define MUST(x) \
  do {          \
    if (!(x)) say("line %d: %s", __LINE__, #x); \
  } while (0)

typedef struct {
  bool used;
  VABufferType type;
  uint32_t len;
  uint8_t *data;
  bool mapped;
} Buf;
static Buf bufs[64];
static VACodedBufferSegment segments[2];
static uint8_t coded[1 << 20];
static int surfaces, image_data;
static bool begun;
static VABufferID given[64];
static int given_n;
static VASurfaceID held = VA_INVALID_SURFACE;
static bool filled;

static VADisplay display(int fd) {
  MUST(fd == -1);
  alive++;
  return &alive;
}
static VAStatus initialize(VADisplay d, int *a, int *b) {
  MUST(d == &alive);
  *a = 1;
  *b = 20;
  return VA_STATUS_SUCCESS;
}
static VAStatus terminate(VADisplay d) {
  (void)d;
  alive--;
  return VA_STATUS_SUCCESS;
}
static VAMessageCallback callback(VADisplay d, VAMessageCallback c, void *u) {
  (void)d, (void)u;
  MUST(!c);
  return NULL;
}
static int most(VADisplay d) {
  (void)d;
  return 4;
}
static VAStatus entrypoints(VADisplay d, VAProfile p, VAEntrypoint *e, int *n) {
  (void)d;
  MUST(p == VAProfileAV1Profile0 && *n >= 4);
  e[0] = VAEntrypointVLD;
  e[1] = how & LOW_POWER ? VAEntrypointEncSliceLP : VAEntrypointEncSlice;
  *n = how & NO_CARD ? 1 : 2;
  return VA_STATUS_SUCCESS;
}
static VAStatus attributes(VADisplay d, VAProfile p, VAEntrypoint e, VAConfigAttrib *a, int n) {
  (void)d, (void)p;
  MUST(e == (how & LOW_POWER ? VAEntrypointEncSliceLP : VAEntrypointEncSlice));
  for (int i = 0; i < n; i++) {
    VAConfigAttribValEncAV1 t = {.value = 0};
    VAConfigAttribValEncAV1Ext1 u = {.value = 0};
    VAConfigAttribValEncAV1Ext2 v = {.value = 0};
    switch (a[i].type) {
      case VAConfigAttribRTFormat: a[i].value = VA_RT_FORMAT_YUV420 | VA_RT_FORMAT_YUV420_10; break;
      case VAConfigAttribRateControl: a[i].value = how & FIXED_ONLY ? VA_RC_CQP : how & VARIES ? VA_RC_CQP | VA_RC_VBR : VA_RC_CQP | VA_RC_CBR | VA_RC_VBR; break;
      case VAConfigAttribEncPackedHeaders: a[i].value = how & OWN_HEADERS ? VA_ENC_PACKED_HEADER_NONE : VA_ENC_PACKED_HEADER_SEQUENCE | VA_ENC_PACKED_HEADER_PICTURE; break;
      case VAConfigAttribMaxPictureWidth: a[i].value = how & SMALL ? 256 : 8192; break;
      case VAConfigAttribMaxPictureHeight: a[i].value = 4352; break;
      case VAConfigAttribEncAV1:
        t.bits.support_palette_mode = VA_FEATURE_SUPPORTED;
        t.bits.support_restoration = how & STRANGE ? VA_FEATURE_REQUIRED : VA_FEATURE_SUPPORTED;
        a[i].value = t.value;
        break;
      case VAConfigAttribEncAV1Ext1:
        u.bits.interpolation_filter = 0x1f;
        a[i].value = u.value;
        break;
      case VAConfigAttribEncAV1Ext2:
        if (how & VARIES) break;
        v.bits.obu_size_bytes_minus1 = how & LOW_POWER ? 1 : 3;
        v.bits.tx_mode_support = 6;
        a[i].value = v.value;
        break;
      default: say("asked for attribute %d", a[i].type);
    }
  }
  return VA_STATUS_SUCCESS;
}
static VAStatus create_config(VADisplay d, VAProfile p, VAEntrypoint e, VAConfigAttrib *a, int n, VAConfigID *id) {
  (void)d, (void)p, (void)e;
  MUST(n == (how & OWN_HEADERS ? 2 : 3) && a[1].value == (how & VARIES ? VA_RC_VBR : VA_RC_CBR));
  alive++;
  *id = 7;
  return VA_STATUS_SUCCESS;
}
static VAStatus destroy_config(VADisplay d, VAConfigID id) {
  (void)d;
  MUST(id == 7);
  alive--;
  return VA_STATUS_SUCCESS;
}
static VAStatus create_surfaces(VADisplay d, unsigned f, unsigned w, unsigned h, VASurfaceID *s, unsigned n, VASurfaceAttrib *a, unsigned an) {
  (void)d;
  MUST(f == VA_RT_FORMAT_YUV420 && w == 320 && h == 192 && an == 1 && a->value.value.i == VA_FOURCC_NV12);
  for (unsigned i = 0; i < n; i++) s[i] = 100 + surfaces++;
  alive += n;
  return VA_STATUS_SUCCESS;
}
static VAStatus destroy_surfaces(VADisplay d, VASurfaceID *s, int n) {
  (void)d;
  MUST(s[0] >= 100);
  alive -= n;
  return VA_STATUS_SUCCESS;
}
static VAStatus create_context(VADisplay d, VAConfigID c, int w, int h, int flag, VASurfaceID *s, int n, VAContextID *id) {
  (void)d, (void)s;
  MUST(c == 7 && w == 320 && h == 192 && flag == VA_PROGRESSIVE && n == 3);
  if (how & REFUSES) return VA_STATUS_ERROR_RESOLUTION_NOT_SUPPORTED;
  alive++;
  *id = 9;
  held = VA_INVALID_SURFACE;
  next_frame = 0;
  return VA_STATUS_SUCCESS;
}
static VAStatus destroy_context(VADisplay d, VAContextID id) {
  (void)d;
  MUST(id == 9 && !begun);
  alive--;
  return VA_STATUS_SUCCESS;
}
static VAStatus create_buffer(VADisplay d, VAContextID c, VABufferType t, unsigned size, unsigned n, void *data, VABufferID *id) {
  (void)d;
  MUST(c == 9 && n == 1 && size > 0);
  for (int i = 0; i < 64; i++) {
    if (bufs[i].used) continue;
    bufs[i] = (Buf){.used = true, .type = t, .len = size};
    if (data) {
      bufs[i].data = malloc(size);
      memcpy(bufs[i].data, data, size);
    } else {
      MUST(t == VAEncCodedBufferType);
    }
    alive++;
    *id = i;
    return VA_STATUS_SUCCESS;
  }
  say("too many buffers");
  return VA_STATUS_ERROR_MAX_NUM_EXCEEDED;
}
static VAStatus destroy_buffer(VADisplay d, VABufferID id) {
  (void)d;
  MUST(id < 64 && bufs[id].used && !bufs[id].mapped);
  free(bufs[id].data);
  bufs[id] = (Buf){0};
  alive--;
  return VA_STATUS_SUCCESS;
}
static VAStatus map(VADisplay d, VABufferID id, void **to) {
  (void)d;
  MUST(id < 64 && bufs[id].used && !bufs[id].mapped);
  bufs[id].mapped = true;
  *to = bufs[id].type == VAEncCodedBufferType ? (void *)segments : bufs[id].data;
  return VA_STATUS_SUCCESS;
}
static VAStatus unmap(VADisplay d, VABufferID id) {
  (void)d;
  MUST(id < 64 && bufs[id].mapped);
  bufs[id].mapped = false;
  return VA_STATUS_SUCCESS;
}
static VAStatus formats(VADisplay d, VAImageFormat *f, int *n) {
  (void)d;
  memset(f, 0, 2 * sizeof *f);
  f[0].fourcc = VA_FOURCC_I420;
  f[1].fourcc = VA_FOURCC_NV12;
  *n = 2;
  return VA_STATUS_SUCCESS;
}
// Rows longer than the picture, as real cards have them.
static VAStatus create_image(VADisplay d, VAImageFormat *f, int w, int h, VAImage *m) {
  MUST(f->fourcc == VA_FOURCC_NV12);
  memset(m, 0, sizeof *m);
  m->image_id = 55;
  m->pitches[0] = m->pitches[1] = w + 64;
  m->offsets[1] = (w + 64) * (h + 8);
  uint8_t *room = calloc(1, (w + 64) * (h + 8) * 3 / 2);
  create_buffer(d, 9, VAImageBufferType, (w + 64) * (h + 8) * 3 / 2, 1, room, &m->buf);
  free(room);
  image_data = m->buf;
  alive++;
  return VA_STATUS_SUCCESS;
}
static VAStatus destroy_image(VADisplay d, VAImageID id) {
  MUST(id == 55);
  destroy_buffer(d, image_data);
  alive--;
  return VA_STATUS_SUCCESS;
}
static VAStatus put_image(VADisplay d, VASurfaceID s, VAImageID id, int x, int y, unsigned w, unsigned h, int dx, int dy, unsigned dw, unsigned dh) {
  (void)d;
  MUST(s >= 100 && id == 55 && !x && !y && !dx && !dy && w == 320 && h == 192 && dw == w && dh == h && !bufs[image_data].mapped);
  filled = true;
  return VA_STATUS_SUCCESS;
}
static VAStatus begin(VADisplay d, VAContextID c, VASurfaceID s) {
  (void)d;
  MUST(c == 9 && s >= 100 && !begun && filled);
  begun = true;
  given_n = 0;
  return VA_STATUS_SUCCESS;
}
static VAStatus render(VADisplay d, VAContextID c, VABufferID *b, int n) {
  (void)d;
  MUST(c == 9 && begun);
  for (int i = 0; i < n && given_n < 64; i++) given[given_n++] = b[i];
  return VA_STATUS_SUCCESS;
}

static uint32_t get(const uint8_t *d, uint32_t at, uint32_t n) {
  uint32_t v = 0;
  for (; n--; at++) v = v << 1 | (d[at / 8] >> (7 - at % 8) & 1);
  return v;
}
static void set(uint8_t *d, uint32_t at, uint32_t n, uint32_t v) {
  while (n--) {
    d[at / 8] = (d[at / 8] & ~(128 >> at % 8)) | (v >> n & 1 ? 128 >> at % 8 : 0);
    at++;
  }
}

static VAStatus end(VADisplay d, VAContextID c) {
  (void)d;
  MUST(c == 9 && begun);
  begun = false;
  const VAEncPictureParameterBufferAV1 *q = NULL;
  const VAEncSequenceParameterBufferAV1 *s = NULL;
  const VAEncPackedHeaderParameterBuffer *next = NULL, *head = NULL;
  const uint8_t *seq = NULL, *pic = NULL;
  uint32_t seq_len = 0, pic_len = 0;
  int tiles = 0;
  for (int i = 0; i < given_n; i++) {
    const Buf *b = &bufs[given[i]];
    MUST(b->used);
    const VAEncMiscParameterBuffer *m = (const void *)b->data;
    switch (b->type) {
      case VAEncPictureParameterBufferType: q = (const void *)b->data; break;
      case VAEncSequenceParameterBufferType: s = (const void *)b->data; break;
      case VAEncPackedHeaderParameterBufferType: next = (const void *)b->data; break;
      case VAEncPackedHeaderDataBufferType:
        MUST(next && !next->has_emulation_bytes && (next->bit_length + 7) / 8 == b->len);
        if (next && next->type == VAEncPackedHeaderSequence) seq = b->data, seq_len = b->len;
        else if (next && next->type == VAEncPackedHeaderPicture) pic = b->data, pic_len = b->len, head = next;
        else say("a header of another kind");
        next = NULL;
        break;
      case VAEncSliceParameterBufferType:
        MUST(b->len == sizeof(VAEncTileGroupBufferAV1) && !((const VAEncTileGroupBufferAV1 *)b->data)->tg_end);
        tiles++;
        break;
      case VAEncMiscParameterBufferType:
        if (m->type == VAEncMiscParameterTypeRateControl) speed = ((const VAEncMiscParameterRateControl *)m->data)->bits_per_second;
        else MUST(m->type == VAEncMiscParameterTypeHRD || (m->type == VAEncMiscParameterTypeFrameRate && ((const VAEncMiscParameterFrameRate *)m->data)->framerate <= 60));
        break;
      default: say("a buffer of kind %d", b->type);
    }
  }
  MUST(q && tiles == 1);
  if (!q) return VA_STATUS_ERROR_INVALID_PARAMETER;
  const bool key = q->picture_flags.bits.frame_type == 0;
  MUST(key == (s != NULL) && (!s || (s->intra_period > 0 && s->intra_period < 65536)));
  MUST(q->frame_width_minus_1 == 319 && q->frame_height_minus_1 == 191 && q->coded_buf < 64 && bufs[q->coded_buf].type == VAEncCodedBufferType);
  MUST(q->tile_cols == 1 && q->tile_rows == 1 && q->width_in_sbs_minus_1[0] == 4 && q->height_in_sbs_minus_1[0] == 2);
  MUST(q->reconstructed_frame != held);
  if (key) next_frame = 0;
  else MUST(held != VA_INVALID_SURFACE && q->reference_frames[q->ref_frame_idx[0]] == held && q->ref_frame_ctrl_l0.value == 1);
  held = q->reconstructed_frame;
  // The clip starts afresh at 0 and 7; later ones build on the one before.
  static int at_clip;
  at_clip = key ? (at_clip == 6 ? 7 : 0) : at_clip + 1;
  if (at_clip > 11) at_clip = 11;
  const uint8_t *p = clip + 1;
  uint32_t len;
  for (int i = 0;; i++) {
    memcpy(&len, p + 40, 4);
    if (i == at_clip) break;
    p += 44 + len;
  }
  MUST(p[0] == key);
  uint8_t *to = coded;
  if (how & OWN_HEADERS) {
    MUST(!pic && !seq);
    static const uint8_t bad[] = {0x32, 4, 0x10, 0, 0, 0};
    memcpy(to, bad, sizeof bad);
    to += sizeof bad;
  } else {
    MUST(pic && key == (seq != NULL));
    if (!pic) return VA_STATUS_ERROR_INVALID_PARAMETER;
    if (seq) {
      memcpy(to, seq, seq_len);
      to += seq_len;
    }
    // What's said twice has to agree.
    MUST(q->size_in_bits_frame_hdr_obu == head->bit_length);
    MUST(get(pic, q->bit_offset_qindex, 8) == q->base_qindex);
    MUST(get(pic, q->bit_offset_segmentation, 1) == 0);
    MUST(get(pic, q->bit_offset_loopfilter_params, 6) == q->filter_level[0] && get(pic, q->bit_offset_loopfilter_params + 12, 6) == q->filter_level_u);
    MUST(get(pic, q->bit_offset_cdef_params, 2) == q->cdef_damping_minus_3 && get(pic, q->bit_offset_cdef_params + 2, 2) == q->cdef_bits);
    MUST(q->size_in_bits_cdef_params == 4 + (12u << q->cdef_bits));
    const uint32_t front = 1 + (how & LOW_POWER ? 2 : 4);
    MUST(q->byte_offset_frame_hdr_obu_size == (key ? seq_len : 0) + 1 && pic[0] == 0x1a);
    // Its own values, and strengths that take more room than ours.
    uint8_t mine[128] = {0};
    MUST(pic_len < 100);
    uint32_t n = 0;
    for (; n < q->bit_offset_cdef_params; n++) set(mine, n, 1, get(pic, n, 1));
    set(mine, q->bit_offset_qindex, 8, p[11]);
    for (int i = 0; i < 4; i++) set(mine, q->bit_offset_loopfilter_params + 6 * i, 6, p[12 + i]);
    set(mine, n, 2, p[18] - 3);
    set(mine, n + 2, 2, p[19]);
    n += 4;
    for (int i = 0; i < 1 << p[19]; i++, n += 12) {
      set(mine, n, 6, p[20 + i]);
      set(mine, n + 6, 6, p[28 + i]);
    }
    for (uint32_t i = q->bit_offset_cdef_params + q->size_in_bits_cdef_params; i < head->bit_length; i++) set(mine, n++, 1, get(pic, i, 1));
    const uint32_t bytes = (n + 7) / 8, body = bytes - front;
    for (uint32_t i = 1; i < front; i++) mine[i] = (body >> 7 * (i - 1) & 127) | (i + 1 < front ? 128 : 0);
    memcpy(to, mine, bytes);
    to += bytes;
  }
  *to++ = 4 << 3 | 2;
  for (int i = 0; i < 4; i++) *to++ = (len >> 7 * i & 127) | (i < 3 ? 128 : 0);
  memcpy(to, p + 44, len);
  to += len;
  // In two pieces, as drivers may give it.
  segments[0] = (VACodedBufferSegment){.size = 9, .buf = coded, .next = &segments[1], .status = how & DAMAGED ? VA_CODED_BUF_STATUS_BAD_BITSTREAM : 0};
  segments[1] = (VACodedBufferSegment){.size = to - coded - 9, .buf = coded + 9};
  return VA_STATUS_SUCCESS;
}
static VAStatus sync2(VADisplay d, VASurfaceID s, uint64_t ns) {
  (void)d;
  MUST(s >= 100 && ns < 2000000000 && !begun);
  if (how & VARIES) return VA_STATUS_ERROR_UNIMPLEMENTED;
  return how & HANGS ? VA_STATUS_ERROR_TIMEDOUT : VA_STATUS_SUCCESS;
}
static VAStatus sync1(VADisplay d, VASurfaceID s) {
  (void)d;
  MUST(s >= 100 && how & VARIES);
  return VA_STATUS_SUCCESS;
}

// Null to go back to the PC's own library.
void lv_pretend_va(const uint8_t *data, size_t len, int which) {
  static const LvVa va = {
      .vaInitialize = initialize,
      .vaTerminate = terminate,
      .vaSetErrorCallback = callback,
      .vaSetInfoCallback = callback,
      .vaMaxNumEntrypoints = most,
      .vaQueryConfigEntrypoints = entrypoints,
      .vaGetConfigAttributes = attributes,
      .vaCreateConfig = create_config,
      .vaDestroyConfig = destroy_config,
      .vaCreateSurfaces = create_surfaces,
      .vaDestroySurfaces = destroy_surfaces,
      .vaCreateContext = create_context,
      .vaDestroyContext = destroy_context,
      .vaCreateBuffer = create_buffer,
      .vaDestroyBuffer = destroy_buffer,
      .vaMapBuffer = map,
      .vaUnmapBuffer = unmap,
      .vaBeginPicture = begin,
      .vaRenderPicture = render,
      .vaEndPicture = end,
      .vaSyncSurface = sync1,
      .vaSyncSurface2 = sync2,
      .vaMaxNumImageFormats = most,
      .vaQueryImageFormats = formats,
      .vaCreateImage = create_image,
      .vaDestroyImage = destroy_image,
      .vaPutImage = put_image,
      .vaGetDisplayDRM = display,
  };
  clip = data;
  clip_len = len;
  how = which;
  said[0] = 0;
  filled = false;
  lv_va_use(data ? &va : NULL);
}
int lv_pretend_alive(void) { return alive; }
const char *lv_pretend_said(void) { return said; }
uint32_t lv_pretend_speed(void) { return speed; }
