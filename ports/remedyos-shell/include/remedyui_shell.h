#ifndef REMEDYUI_SHELL_H
#define REMEDYUI_SHELL_H
#include <stdint.h>
#include <stddef.h>

#define RUI_SHELL_VERSION 1u
#define RUI_SHELL_HABITAT 1u
#define RUI_SHELL_TASKBAR 2u
#define RUI_SHELL_DRAWER 3u
#define RUI_SHELL_STATUS 4u
#define RUI_SHELL_PANEL 5u
#define RUI_SHELL_KIND_CAPACITY 8u
#define RUI_SHELL_LAUNCHER 1u
#define RUI_SHELL_APP 2u
#define RUI_SHELL_SYSTEM 3u
#define RUI_SHELL_HEADING 4u
#define RUI_SHELL_FILTER 5u
#define RUI_SHELL_LABEL 6u
#define RUI_SHELL_HOVER 1u
#define RUI_SHELL_ACTIVE 2u
#define RUI_SHELL_EXTERNAL_ICON 4u
#define RUI_SHELL_MUTED 8u
#define RUI_SHELL_MAX_WIDTH 8192u
#define RUI_SHELL_MAX_HEIGHT 1024u
#define RUI_SHELL_MAX_PIXELS 2097152u
#define RUI_SHELL_MAX_ITEMS 256u

typedef struct {
    uint32_t version, kind, width, height, count;
    uint32_t panel, foreground, accent, border;
} RuiShellBar;

typedef struct {
    int32_t x, y, w, h;
    uint32_t role, flags;
    uint8_t label[72];
} RuiShellItem;

#define RUI_SHELL_VERSION_V2 2u
#define RUI_SHELL_COLOR 16u
#define RUI_SHELL_EDIT 32u
#define RUI_SHELL_CARET 64u
#define RUI_SHELL_WRAP 128u
#define RUI_SHELL_TEXT_CAPACITY 65536u

typedef struct {
    int32_t x, y, w, h;
    uint32_t role, flags, text_offset, text_len;
    uint32_t foreground, selection_bg, selection_fg, caret_color, anchor, focus;
    int32_t scroll_x;
} RuiShellItemV2;

typedef struct { uint32_t byte; int32_t x, y, h; } RuiShellStop;

#define RUI_SCENE_RECT 1u
#define RUI_SCENE_ELLIPSE 2u
#define RUI_SCENE_RING 3u
#define RUI_SCENE_VGRAD 4u
#define RUI_SCENE_RADIAL 5u
#define RUI_SCENE_GRID 6u
#define RUI_SCENE_TEXT 7u
#define RUI_SCENE_LINE 8u
#define RUI_SCENE_SHADOW 9u
#define RUI_SCENE_MAX_HEIGHT 4096u

typedef struct {
    int32_t x, y, w, h;
    uint32_t kind, color;
    int32_t arg0, arg1;
    uint32_t text_offset, text_len, stops[5];
} RuiSceneOp;

#ifdef __cplusplus
extern "C" {
#endif
typedef struct { uint32_t x, y, w, h; } RuiShellView;
void *rui_shell_create(void);
void *rui_shell_create_with_font(const uint8_t *data, size_t len);
int32_t rui_shell_render_view_v2(void *ctx, const RuiShellBar *bar, const RuiShellItemV2 *items,
                                const uint8_t *pool, size_t pool_len, RuiShellView view,
                                uint32_t *pixels, size_t words, size_t stride);
int32_t rui_shell_render(void *ctx, const RuiShellBar *bar, const RuiShellItem *items,
                         uint32_t *pixels, size_t words, size_t stride);
int32_t rui_shell_render_v2(void *ctx, const RuiShellBar *bar, const RuiShellItemV2 *items,
                            const uint8_t *pool, size_t pool_len, uint32_t *pixels, size_t words, size_t stride);
int32_t rui_shell_stops_v2(void *ctx, const RuiShellBar *bar, const RuiShellItemV2 *item,
                           const uint8_t *pool, size_t pool_len, RuiShellStop *out, size_t capacity);
int32_t rui_scene_render(void *ctx, uint32_t width, uint32_t height, const RuiSceneOp *ops, size_t count,
                         const uint8_t *pool, size_t pool_len, uint32_t *pixels, size_t words, size_t stride);
void rui_shell_destroy(void *ctx);
#ifdef __cplusplus
}
#endif
#endif
