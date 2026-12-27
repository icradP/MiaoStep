// SPDX-License-Identifier: AGPL-3.0-only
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
    const uint32_t *data; // BGRA, premultiplied, valid until the next sample.
    float x, y;           // top-left relative to the physical pointer in points
    uint32_t pixels, fps;
} MiaoFrame;
const char *miaostep_name(uint32_t index);
void miaostep_options(uint8_t roll, uint8_t sit, uint8_t volume);
void miaostep_reset(void);
MiaoFrame miaostep_frame(MiaoInput input);

// Passed only on settings changes. Lengths use logical screen points.
typedef struct {
    float speed, gap, delay, turn, dashMin, dashSpeed, start, stand;
    float sitAfter, stretchAfter, stretchDuration, lieAfter, sleepAfter, sleepBlend;
    float napAfter, wakeDistance, wakeDuration, shadow, rollSpeed, homeSpeed, homeWait, idleGap;
    uint8_t stretch, lie, sleep, quickNap, sleepFx, signature, position, shakeFall, idlePosition;
} MiaoBehavior;
typedef struct {
    float head, eyes, ears, torso, height, legs, paws, tail, tailWidth, sway, tailSway;
    uint32_t fur, eye;
    uint8_t blink, earMotion;
} MiaoDetails;
void miaostep_configure(uint32_t skin, MiaoBehavior options, MiaoDetails details);
uint32_t miaostep_default_color(uint32_t skin, uint32_t slot);
MiaoFrame miaostep_preview(uint32_t skin, MiaoDetails details, uint32_t pose, float yaw);
