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

#ifdef __cplusplus
extern "C" {
#endif
void *rui_shell_create(void);
int32_t rui_shell_render(void *ctx, const RuiShellBar *bar, const RuiShellItem *items,
                         uint32_t *pixels, size_t words, size_t stride);
void rui_shell_destroy(void *ctx);
#ifdef __cplusplus
}
#endif
#endif
