#pragma once
#include <stdbool.h>
#include <stdint.h>

typedef struct AttnTileHandle AttnTileHandle;

typedef struct {
  bool drew;
  bool animating;
  bool asked;
  bool edited;
  float height;
  double wake_after;
} AttnTileFrame;

AttnTileHandle *attn_tile_view_new(void *layer, float w, float h, float scale, bool dark, void (*wake)(void *), void *context);
void attn_tile_view_resize(AttnTileHandle *v, float w, float h, float scale);
AttnTileFrame attn_tile_view_frame(AttnTileHandle *v);
void attn_tile_view_touch(AttnTileHandle *v, uint64_t id, int32_t phase, float x, float y, double time, bool pen, float size);
void attn_tile_view_key(AttnTileHandle *v, const char *name, bool down, bool shift);
bool attn_tile_view_drags(AttnTileHandle *v, float x, float y);
void attn_tile_view_set_fits(AttnTileHandle *v, bool fits, bool view_only);
char *attn_tile_view_editor(AttnTileHandle *v);
void attn_tile_view_typed(AttnTileHandle *v, const char *now, uint32_t start, uint32_t end);
void attn_tile_view_leave_field(AttnTileHandle *v);
bool attn_tile_view_caret(AttnTileHandle *v, float (*caret)[4]);
void attn_tile_view_shown(AttnTileHandle *v, bool shown);
void attn_tile_view_set_dark(AttnTileHandle *v, bool dark);
void attn_tile_view_set_module(AttnTileHandle *v, const char *name, const char *entry, const char *files, const char *subject);
void attn_tile_view_feed(AttnTileHandle *v, const char *fed);
void attn_tile_view_answer(AttnTileHandle *v, const char *answer);
void attn_tile_view_act(AttnTileHandle *v, const char *action);
char *attn_tile_view_change_times(AttnTileHandle *v, const char *machine);
char *attn_tile_view_take_asks(AttnTileHandle *v);
char *attn_tile_view_take_writes(AttnTileHandle *v);
char *attn_tile_timing(uint32_t reps, const char *machine, bool *stopped);
void attn_tile_string_free(char *s);
void attn_tile_view_free(AttnTileHandle *v);
