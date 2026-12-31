// SPDX-License-Identifier: AGPL-3.0-only
#include <stddef.h>
#include <stdint.h>

typedef struct {
    // x and y in logical desktop points, with y increasing downwards.
    float dt, x, y, left, top, right, bottom, peak;
    int32_t wheel, volume;
    uint32_t skin;
    float points, scale;
    uint8_t buttons, role, loading, paint;
} MiaoInput;

typedef struct {
    const uint32_t *data;
    float x, y, points;
    uint32_t pixels;
    uint64_t revision;
} MiaoToy;

typedef struct {
    const uint32_t *data; // BGRA, premultiplied, valid until the next sample.
    float x, y;           // top-left relative to the physical pointer in points
    uint32_t pixels, fps;
    float points;         // actual logical width for this frame
    const uint32_t *entry_data; // Optional trailing half, same format and dimensions.
    float entry_x, entry_y;
    const uint32_t *marker_data; // Separate only if the cat trails outside the bitmap.
    uint32_t marker_pixels;
    float marker_x, marker_y, marker_points;
    uint8_t attached, yarn;
    const MiaoToy *toys;
    uint32_t toy_count;
} MiaoFrame;

typedef struct {
    float left, top, right, bottom;
} MiaoDisplay;

void miaostep_set_displays(const MiaoDisplay *displays, const uint32_t *ids, size_t count);
uint32_t miaostep_parked_hit(float x, float y);
size_t miaostep_hit_boxes(MiaoDisplay *boxes, size_t capacity);
// 0 disabled, 1 preflight only, 2 observe the screen under (x, y).
uint8_t miaostep_screen_mode(float *x, float *y);
void miaostep_screen_access(uint8_t available);
void miaostep_screen_grid(MiaoDisplay display, const uint8_t *luma, size_t count);
uint8_t miaostep_light_rate(MiaoDisplay display);
void miaostep_light_grid(MiaoDisplay display, const uint32_t *rgb, size_t count);
void miaostep_light_remove(MiaoDisplay display, uint8_t unavailable);
void miaostep_light_stop(void);
typedef struct { uint32_t action, modifiers, key; } MiaoBinding;
size_t miaostep_binding_capacity(void);
size_t miaostep_bindings(MiaoBinding *items, size_t capacity);
void miaostep_report_keys(const uint32_t *actions, size_t count);
uint8_t miaostep_command(uint32_t action);
uint8_t miaostep_follow_enabled(void);
uint8_t miaostep_pet_visible(void);
uint32_t miaostep_skin_count(void);
const char *miaostep_name(uint32_t index);
uint32_t miaostep_current_skin(void);
uint32_t miaostep_size_choice(void);
uint8_t miaostep_volume_enabled(void);
uint8_t miaostep_roll_enabled(void);
uint8_t miaostep_roll_mode(void);
uint8_t miaostep_auto_pause(void);
uint8_t miaostep_allow_cat_over_panel(void);

void miaostep_select_skin(uint32_t index);
void miaostep_select_size(uint32_t points);
void miaostep_reload_profile(void);
void miaostep_show_updates(void);
void miaostep_reset_tracking(void);
void miaostep_reset(void);
MiaoFrame miaostep_frame(MiaoInput input, float short_edge, uint8_t keep_arrow);

// Unified WebView Panel Bridge
char *miaostep_panel_rpc(const char *request_json);
void miaostep_free_string(char *ptr);
uint8_t *miaostep_panel_get(const char *path, const char **out_mime, size_t *out_len);
void miaostep_free_bytes(uint8_t *ptr, size_t len);

// The coordinates of the cursor frame are its hotspot. Tile coordinates
// are absolute, measured from the same Y-down desktop origin as MiaoInput.
uint8_t miaostep_chalk_command(uint32_t action);
MiaoToy miaostep_chalk_input(float x, float y, uint8_t kind);
size_t miaostep_chalk_tiles(MiaoToy *items, size_t capacity);
