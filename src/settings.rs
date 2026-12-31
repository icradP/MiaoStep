// SPDX-License-Identifier: AGPL-3.0-only
//! The default profile is embedded at build time. Only settings.json is watched.
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

// A profile can contain four 128 × 64 RGBA yarn layers encoded as Base64.
const PROFILE_LIMIT: u64 = 320 * 1024;

// Some JSON editors preserve a decimal suffix even for 120.0. Accept
// numeric values with the panel's midpoint rounding, then apply the usual
// per-control limits in validated(). A plain u32 would reject the profile.
trait Whole: Sized {
    fn from_rounded(n: f64) -> Self;
}
impl Whole for u8 {
    fn from_rounded(n: f64) -> Self {
        if !n.is_finite() || n <= 0. {
            0
        } else if n >= f64::from(u8::MAX) {
            u8::MAX
        } else {
            n.round_ties_even() as u8
        }
    }
}
impl Whole for u32 {
    fn from_rounded(n: f64) -> Self {
        if !n.is_finite() || n <= 0. {
            0
        } else if n >= f64::from(u32::MAX) {
            u32::MAX
        } else {
            n.round_ties_even() as u32
        }
    }
}
impl Whole for usize {
    fn from_rounded(n: f64) -> Self {
        u32::from_rounded(n) as usize
    }
}

fn whole_number<'de, D, T>(input: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Whole,
{
    f64::deserialize(input).map(T::from_rounded)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub skin: String,
    #[serde(deserialize_with = "whole_number")]
    pub size: usize,
    #[serde(deserialize_with = "whole_number")]
    pub size_points: u32,
    pub auto_size: bool,
    #[serde(deserialize_with = "whole_number")]
    pub pet_opacity: u8,
    pub shadow_strength: f32,
    pub ambient_enabled: bool,
    pub ambient_auto: bool,
    #[serde(deserialize_with = "whole_number")]
    pub ambient_strength: u8,
    pub ambient_color: crate::cat::Ink,
    pub cursor: String,
    pub cursor_mode: bool,
    pub cursor_collision: bool,
    pub cursor_radius: f32,
    pub yarn_collision: bool,
    pub yarn_model: crate::yarn::Design,
    pub toys_enabled: bool,
    #[serde(deserialize_with = "whole_number")]
    pub toy_count: u8,
    pub toy_autoplay: bool,
    pub toy_fetch: bool,
    pub toy_random: bool,
    pub toy_varied_counts: bool,
    pub toy_varied_routes: bool,
    pub toy_varied_duration: bool,
    pub toy_varied_motion: bool,
    pub toy_quit_chance: f32,
    pub toy_keep_chance: f32,
    #[serde(deserialize_with = "whole_number")]
    pub toy_fetch_rounds: u8,
    pub toy_rest_seconds: f32,
    pub parked_idle_variation: f32,
    pub toy_tease: bool,
    pub toy_tease_pounce: bool,
    pub toy_tease_chance: f32,
    #[serde(deserialize_with = "whole_number")]
    pub toy_tease_tries: u8,
    pub toy_tease_seconds: f32,
    pub toy_mixed: bool,
    pub toy_style: Option<crate::yarn::Style>,
    pub toy_size: f32,
    pub toy_slots: Vec<crate::yarn::ToySlot>,
    pub toy_inertia: f32,
    pub toy_watch: bool,
    pub toy_watch_s: f32,
    pub toy_no_wake: bool,
    pub toy_play_dozing: bool,
    pub toy_idle_s: f32,
    pub toy_interest: f32,
    pub toy_delivery: f32,
    pub toy_invite: bool,
    pub toy_help: bool,
    pub toy_meow: bool,
    pub toy_bubble: bool,
    pub toy_message: String,
    pub toy_wait_s: f32,
    #[serde(deserialize_with = "whole_number")]
    pub toy_wait_pose: u8,
    #[serde(deserialize_with = "whole_number")]
    pub toy_tries: u8,
    pub toy_fallback: bool,
    pub toy_push_loop: bool,
    #[serde(deserialize_with = "whole_number")]
    pub toy_push_route: u8,
    pub pickup: bool,
    pub pickup_delay: f32,
    pub fence_enabled: bool,
    pub activity_fence: Vec<crate::desktop::fence::Fence>,
    pub roam_enabled: bool,
    pub roam_screen: bool,
    pub roam_screen_gap: f32,
    #[serde(deserialize_with = "whole_number")]
    pub roam_interest: u8,
    pub roam_interval: f32,
    pub toy_push_forever: bool,
    pub toy_push_seconds: f32,
    pub toy_reverse_chance: f32,
    pub toy_miss: bool,
    pub toy_miss_chance: f32,
    pub parked_sleep_timer: bool,
    pub parked_sleep_s: f32,
    pub parked_pat: bool,
    pub parked_wake_chance: f32,
    pub parked_tail_reply: bool,
    pub toy_push: bool,
    pub toy_push_weight: f32,
    pub toy_bat: bool,
    pub toy_bat_weight: f32,
    pub toy_hunt: bool,
    pub toy_hunt_weight: f32,
    #[serde(deserialize_with = "whole_number")]
    pub toy_hunt_rounds: u8,
    pub toy_tidy: bool,
    pub toy_tidy_weight: f32,
    #[serde(deserialize_with = "whole_number")]
    pub toy_corner: u8,
    pub toy_run_weight: f32,
    pub toy_dash_weight: f32,
    pub toy_portal_weight: f32,
    #[serde(deserialize_with = "whole_number")]
    pub fps: u32,
    #[serde(deserialize_with = "whole_number")]
    pub transition_fps: u32,
    #[serde(deserialize_with = "whole_number")]
    pub idle_fps: u32,
    #[serde(deserialize_with = "whole_number")]
    pub sleep_fps: u32,
    #[serde(deserialize_with = "whole_number")]
    pub follow_ms: u32,
    pub follow_speed: f32,
    pub follow_gap: f32,
    #[serde(deserialize_with = "whole_number")]
    pub follow_position: u8,
    pub home_speed: f32,
    #[serde(deserialize_with = "whole_number")]
    pub idle_position: u8,
    pub idle_gap: f32,
    pub follow_enabled: bool,
    pub pet_visible: bool,
    pub hotkeys: crate::controls::Keys,
    pub hotkeys_version: u8,
    pub auto_pause: bool,
    pub auto_check_updates: bool,
    pub actions_enabled: bool,
    pub strike_enabled: bool,
    pub gaze_enabled: bool,
    pub screen_gaze: bool,
    pub focus_nearest: bool,
    pub stop_bounce: bool,
    pub breathing: bool,
    pub idle_tail: bool,
    pub idle_rock: bool,
    pub columbia_sit: bool,

    pub walk: bool,
    pub run: bool,
    pub backstep: bool,
    pub reposition: bool,
    pub left_click: bool,
    pub right_click: bool,
    pub middle_click: bool,
    pub chord: bool,
    pub hold: bool,
    pub drag: bool,
    pub text: bool,
    pub scroll: bool,
    pub soft_shake: bool,
    pub hard_shake: bool,
    pub loading: bool,
    pub resize_pose: bool,
    pub forbidden_pose: bool,
    pub volume: bool,
    pub bubble: bool,
    pub bubble_text: String,
    pub say_click: String,
    pub say_combo: String,
    pub say_hold: String,
    pub say_drag: String,
    pub say_select: String,
    pub say_scroll: String,
    pub say_back: String,
    pub say_run: String,
    pub say_stop: String,
    pub say_sit: String,
    pub say_groom: String,
    pub say_doze: String,
    pub say_sleep: String,
    pub say_wake: String,
    pub say_wait: String,
    pub say_shake: String,
    pub say_left: String,
    pub say_right: String,
    pub say_middle: String,
    pub say_chord: String,
    pub say_multi: String,
    pub say_release: String,
    pub say_drag_end: String,
    pub say_select_end: String,
    pub say_drag_pause: String,
    pub say_select_pause: String,
    pub say_scroll_up: String,
    pub say_scroll_down: String,
    pub say_scroll_end: String,
    pub say_soft_shake: String,
    pub say_hard_shake: String,
    pub say_text: String,
    pub say_move: String,
    pub say_walk: String,
    pub say_turn: String,
    pub say_brake: String,
    pub say_reposition: String,
    pub say_lie: String,
    pub say_stretch: String,
    pub say_wait_end: String,
    pub say_edge: String,
    pub say_resize: String,
    pub say_forbidden: String,
    pub say_link: String,
    pub say_volume_up: String,
    pub say_volume_down: String,
    pub say_mute: String,
    pub say_unmute: String,
    pub say_seconds: f32,
    pub sit: bool,
    pub stretch: bool,
    pub lie: bool,
    pub sleep: bool,
    pub sleep_fx: bool,
    pub sleep_breath_s: f32,
    pub sleep_z_s: f32,
    pub sleep_return_s: f32,
    pub idle_fx: bool,
    pub wake: bool,
    pub quick_nap: bool,
    pub nap_after: f32,
    pub scroll_up: bool,
    pub scroll_down: bool,
    pub blink_fx: bool,
    pub ear_fx: bool,
    pub blink_min_s: f32,
    pub blink_max_s: f32,
    pub blink_s: f32,
    pub ear_min_s: f32,
    pub ear_max_s: f32,
    pub awake_breath_s: f32,
    pub idle_sway: f32,
    pub tail_sway: f32,
    pub groom: bool,
    pub doze: bool,
    pub move_px: f32,
    pub sit_move_px: f32,
    pub nap_cancel: f32,
    pub groom_delay: f32,
    pub groom_s: f32,
    pub doze_delay: f32,
    pub doze_s: f32,
    pub combo_ms: f32,
    pub edge_range: f32,
    pub edge_glide: f32,
    pub corner_arc: f32,
    pub corner_min: f32,
    pub edge_fold_s: f32,
    pub edge_swing_s: f32,
    pub dash: bool,
    pub dash_min: f32,
    pub dash_trigger: f32,
    pub dash_stride: f32,
    pub dash_brake: f32,
    pub dash_speed: f32,
    pub portal: bool,
    pub portal_min: f32,
    pub signature: bool,
    pub custom_rest_schedule: bool,
    pub edge: bool,
    pub edge_line: bool,
    pub walk_speed: f32,
    pub run_speed: f32,
    pub reverse_px: f32,
    pub turn_rate: f32,
    pub return_delay: f32,
    pub resume_turn_px: f32,
    pub resume_hold_s: f32,
    pub click_speed: f32,
    pub combo_speed: f32,
    #[serde(deserialize_with = "whole_number")]
    pub chord_ms: u32,
    pub hold_delay: f32,
    pub long_press: f32,
    pub impact_fx: bool,
    pub impact_ms: f32,
    pub sharp_turn_deg: f32,
    pub sharp_turn_gap: f32,
    pub brake_speed: f32,
    pub stop_delay: f32,
    pub drag_px: f32,
    pub drag_reach: f32,
    pub drag_rebound: f32,
    pub drag_close: f32,
    pub drag_tail: f32,
    pub select_px: f32,
    pub selection_tail: f32,
    pub drag_pause_s: f32,
    pub release_px: f32,
    pub drag_resume_px: f32,
    #[serde(deserialize_with = "whole_number")]
    pub scroll_turns: u8,
    pub scroll_speed: f32,
    pub scroll_tail: f32,
    pub scroll_stop_s: f32,
    pub shake_px: f32,
    pub spin_px: f32,
    pub shake_window: f32,
    pub spin_speed: f32,
    pub sit_after: f32,
    pub stretch_after: f32,
    pub stretch_s: f32,
    pub lie_after: f32,
    pub sleep_after: f32,
    pub sleep_blend_s: f32,
    pub wake_px: f32,
    pub wake_s: f32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            skin: "小黑喵".into(),
            size: 1,
            // A pre-slider profile contains just the old three-way index.
            size_points: 0,
            auto_size: false,
            pet_opacity: 100,
            shadow_strength: 1.,
            ambient_enabled: false,
            ambient_auto: true,
            ambient_strength: 60,
            ambient_color: crate::cat::Ink(0xffc386),
            cursor: "ring".into(),
            cursor_mode: false,
            cursor_collision: false,
            cursor_radius: 8.,
            yarn_collision: true,
            yarn_model: Default::default(),
            toys_enabled: false,
            toy_count: 3,
            toy_autoplay: true,
            toy_fetch: true,
            toy_random: true,
            toy_varied_counts: true,
            toy_varied_routes: true,
            toy_varied_duration: true,
            toy_varied_motion: true,
            toy_quit_chance: 12.,
            toy_keep_chance: 22.,
            toy_fetch_rounds: 5,
            toy_rest_seconds: 16.,
            parked_idle_variation: 20.,
            toy_tease: true,
            toy_tease_pounce: true,
            toy_tease_chance: 55.,
            toy_tease_tries: 2,
            toy_tease_seconds: 8.,
            toy_mixed: false,
            toy_style: None,
            toy_size: 18.,
            toy_slots: Vec::new(),
            toy_inertia: 1.,
            toy_watch: true,
            toy_watch_s: 0.45,
            toy_no_wake: true,
            toy_play_dozing: true,
            toy_idle_s: 6.,
            toy_interest: 70.,
            toy_delivery: 60.,
            toy_invite: true,
            toy_help: true,
            toy_meow: true,
            toy_bubble: true,
            toy_message: "mewo".into(),
            toy_wait_s: 4.5,
            toy_wait_pose: 0,
            toy_tries: 2,
            toy_fallback: true,
            toy_push_loop: true,
            toy_push_route: 0,
            pickup: true,
            pickup_delay: 0.18,
            fence_enabled: false,
            activity_fence: Vec::new(),
            roam_enabled: true,
            roam_screen: true,
            roam_screen_gap: 96.,
            roam_interest: 0,
            roam_interval: 12.,
            toy_push_forever: false,
            toy_push_seconds: 20.,
            toy_reverse_chance: 42.,
            toy_miss: true,
            toy_miss_chance: 28.,
            parked_sleep_timer: true,
            parked_sleep_s: 90.,
            parked_pat: true,
            parked_wake_chance: 75.,
            parked_tail_reply: true,
            toy_push: true,
            toy_push_weight: 22.,
            toy_bat: true,
            toy_bat_weight: 30.,
            toy_hunt: true,
            toy_hunt_weight: 36.,
            toy_hunt_rounds: 3,
            toy_tidy: true,
            toy_tidy_weight: 12.,
            toy_corner: 0,
            toy_run_weight: 35.,
            toy_dash_weight: 16.,
            toy_portal_weight: 5.,
            fps: 120,
            transition_fps: 60,
            idle_fps: 30,
            sleep_fps: 21,
            follow_ms: 64,
            follow_speed: 1.,
            follow_gap: 0.,
            follow_position: 0,
            home_speed: 90.,
            idle_position: 0,
            idle_gap: 0.,
            follow_enabled: true,
            pet_visible: true,
            hotkeys: Default::default(),
            hotkeys_version: 2,
            auto_pause: true,
            auto_check_updates: true,
            actions_enabled: true,
            strike_enabled: true,
            gaze_enabled: true,
            screen_gaze: true,
            focus_nearest: false,
            stop_bounce: true,
            breathing: true,
            idle_tail: true,
            idle_rock: true,
            columbia_sit: true,

            walk: true,
            run: true,
            backstep: true,
            reposition: true,
            left_click: true,
            right_click: true,
            middle_click: true,
            chord: true,
            hold: true,
            drag: true,
            text: true,
            scroll: true,
            soft_shake: true,
            hard_shake: true,
            loading: true,
            resize_pose: true,
            forbidden_pose: true,
            volume: true,
            bubble: true,
            bubble_text: String::new(),
            say_click: String::new(),
            say_combo: String::new(),
            say_hold: String::new(),
            say_drag: String::new(),
            say_select: String::new(),
            say_scroll: String::new(),
            say_back: String::new(),
            say_run: String::new(),
            say_stop: String::new(),
            say_sit: String::new(),
            say_groom: String::new(),
            say_doze: String::new(),
            say_sleep: String::new(),
            say_wake: String::new(),
            say_wait: String::new(),
            say_shake: String::new(),
            say_left: String::new(),
            say_right: String::new(),
            say_middle: String::new(),
            say_chord: String::new(),
            say_multi: String::new(),
            say_release: String::new(),
            say_drag_end: String::new(),
            say_select_end: String::new(),
            say_drag_pause: String::new(),
            say_select_pause: String::new(),
            say_scroll_up: String::new(),
            say_scroll_down: String::new(),
            say_scroll_end: String::new(),
            say_soft_shake: String::new(),
            say_hard_shake: String::new(),
            say_text: String::new(),
            say_move: String::new(),
            say_walk: String::new(),
            say_turn: String::new(),
            say_brake: String::new(),
            say_reposition: String::new(),
            say_lie: String::new(),
            say_stretch: String::new(),
            say_wait_end: String::new(),
            say_edge: String::new(),
            say_resize: String::new(),
            say_forbidden: String::new(),
            say_link: String::new(),
            say_volume_up: String::new(),
            say_volume_down: String::new(),
            say_mute: String::new(),
            say_unmute: String::new(),
            say_seconds: 1.2,
            sit: true,
            stretch: true,
            lie: true,
            sleep: true,
            sleep_fx: true,
            sleep_breath_s: 3.48,
            sleep_z_s: 3.4,
            sleep_return_s: 0.12,
            idle_fx: true,
            wake: true,
            quick_nap: true,
            nap_after: 4.0,
            scroll_up: true,
            scroll_down: true,
            blink_fx: true,
            ear_fx: true,
            blink_min_s: 1.8,
            blink_max_s: 4.5,
            blink_s: 0.16,
            ear_min_s: 2.5,
            ear_max_s: 6.,
            awake_breath_s: 3.7,
            idle_sway: 1.,
            tail_sway: 1.,
            groom: true,
            doze: true,
            move_px: 2.5,
            sit_move_px: 3.5,
            nap_cancel: 1.25,
            groom_delay: 2.15,
            groom_s: 1.85,
            doze_delay: 3.,
            doze_s: 7.0,
            combo_ms: 350.,
            edge_range: 1.,
            edge_glide: 1.,
            corner_arc: 1.,
            corner_min: 1.,
            edge_fold_s: 0.4,
            edge_swing_s: 0.7,
            dash: false,
            dash_min: 480.,
            dash_trigger: 1200.,
            dash_stride: 320.,
            dash_brake: 0.20,
            dash_speed: 1.,
            portal: false,
            portal_min: 800.,
            signature: false,
            custom_rest_schedule: false,
            edge: true,
            edge_line: true,
            walk_speed: 20.0,
            run_speed: 185.0,
            reverse_px: 18.0,
            turn_rate: 1.0,
            return_delay: 0.46,
            resume_turn_px: 3.5,
            resume_hold_s: 0.18,
            click_speed: 1.0,
            combo_speed: 1.7,
            chord_ms: 65,
            hold_delay: 0.35,
            long_press: 0.5,
            impact_fx: true,
            impact_ms: 105.,
            sharp_turn_deg: 120.,
            sharp_turn_gap: 0.18,
            brake_speed: 400.,
            stop_delay: 0.10,
            drag_px: 6.0,
            drag_reach: 1.,
            drag_rebound: 1.,
            drag_close: 1.,
            drag_tail: 0.20,
            select_px: 3.5,
            selection_tail: 0.21,
            drag_pause_s: 0.5,
            release_px: 12.,
            drag_resume_px: 12.,
            scroll_turns: 1,
            scroll_speed: 1.0,
            scroll_tail: 0.16,
            scroll_stop_s: 0.16,
            shake_px: 16.0,
            spin_px: 55.0,
            shake_window: 0.9,
            spin_speed: 1350.0,
            sit_after: 6.0,
            stretch_after: 10.1,
            stretch_s: 2.8,
            lie_after: 13.0,
            sleep_after: 40.0,
            sleep_blend_s: 1.2,
            wake_px: 5.0,
            wake_s: 2.8,
        }
    }
}
pub fn beside(file: &str) -> PathBuf {
    std::env::current_exe()
        .unwrap_or_default()
        .with_file_name(file)
}

pub fn data_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    if !cfg!(test) {
        let local = beside("settings.json");
        if local.is_file()
            && let Some(parent) = local.parent()
        {
            return parent.to_path_buf();
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join("Library/Application Support/MiaoStep");
        }
    }
    #[cfg(windows)]
    if !cfg!(test) {
        let local = beside("settings.json");
        if local.is_file() {
            if let Some(parent) = local.parent() {
                return parent.to_path_buf();
            }
        }
        if let Some(parent) = local.parent() {
            let probe = parent.join(format!("settings.{}.probe", std::process::id()));
            if fs::write(&probe, b"").is_ok() {
                let _ = fs::remove_file(&probe);
                return parent.to_path_buf();
            }
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("MiaoStep");
        }
    }
    beside("settings.json")
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_path_buf()
}

pub fn profile_path() -> PathBuf {
    if cfg!(test) {
        return beside("settings.json");
    }
    data_dir().join("settings.json")
}
// Clockwise from east in screen coordinates (positive Y down).
pub(crate) fn direction(position: u8) -> Option<crate::pose::Vec2> {
    let (x, y) = match position {
        1 => (1., 0.),
        2 => (1., 1.),
        3 => (0., 1.),
        4 => (-1., 1.),
        5 => (-1., 0.),
        6 => (-1., -1.),
        7 => (0., -1.),
        8 => (1., -1.),
        _ => return None,
    };
    Some(crate::pose::vec2(x, y).normalize_or_zero())
}

impl Settings {
    // The standalone pose sampler keeps its original timing. Both desktop
    // hosts and the gallery start from this one interactive profile.
    pub(crate) fn desktop() -> Self {
        Self {
            hotkeys: crate::controls::default_keys(),
            size_points: 112,
            auto_size: true,
            spin_px: 96.,
            spin_speed: 1850.,
            follow_ms: 42,
            turn_rate: 1.24,
            idle_fps: 24,
            sleep_fps: 12,
            nap_after: 3.25,
            nap_cancel: 2.6,
            ..Self::default()
        }
    }
    pub(crate) fn base_points(&self) -> u32 {
        if self.size_points != 0 {
            return self.size_points.clamp(48, 256);
        }
        let legacy = if cfg!(windows) {
            [112, 152, 192]
        } else {
            [152, 190, 224]
        };
        legacy[self.size.min(2)]
    }

    pub(crate) fn canvas_target(&self, short_edge: f32) -> f32 {
        let base = self.base_points() as f32;
        let factor = if self.auto_size && short_edge.is_finite() && short_edge > 0. {
            short_edge / 1080.
        } else {
            1.
        };
        (base * factor).round().clamp(48., 256.)
    }

    pub(crate) fn choose_size(&mut self, points: u32) {
        if points == 0 {
            self.auto_size = !self.auto_size;
        } else {
            self.size_points = points.clamp(48, 256);
            self.auto_size = false;
        }
    }

    pub(crate) fn follow_delay(&self) -> u32 {
        (self.follow_ms as f32 / self.follow_speed)
            .round()
            .clamp(0., 140.) as u32
    }

    pub fn validated(mut self) -> Self {
        self.size = self.size.min(2);
        if self.size_points != 0 {
            self.size_points = self.base_points();
        }
        self.pet_opacity = self.pet_opacity.min(100);
        self.shadow_strength = self.shadow_strength.clamp(0., 1.5);
        self.ambient_strength = self.ambient_strength.min(100);
        self.follow_ms = self.follow_ms.min(140);
        self.follow_speed = self.follow_speed.clamp(0.4, 2.);
        self.follow_gap = self.follow_gap.clamp(0., 160.);
        self.follow_position = self.follow_position.min(8);
        self.home_speed = self.home_speed.clamp(60., 300.);
        self.idle_position = self.idle_position.min(8);
        self.idle_gap = self.idle_gap.clamp(0., 160.);
        self.fps = self.fps.clamp(30, 144);
        self.transition_fps = self.transition_fps.clamp(30, 144);
        self.idle_fps = self.idle_fps.clamp(20, 144);
        self.sleep_fps = self.sleep_fps.clamp(12, 144);
        self.say_seconds = self.say_seconds.clamp(0.4, 3.);
        for line in [
            &mut self.bubble_text,
            &mut self.say_click,
            &mut self.say_combo,
            &mut self.say_hold,
            &mut self.say_drag,
            &mut self.say_select,
            &mut self.say_scroll,
            &mut self.say_back,
            &mut self.say_run,
            &mut self.say_stop,
            &mut self.say_sit,
            &mut self.say_groom,
            &mut self.say_doze,
            &mut self.say_sleep,
            &mut self.say_wake,
            &mut self.say_wait,
            &mut self.say_shake,
            &mut self.say_left,
            &mut self.say_right,
            &mut self.say_middle,
            &mut self.say_chord,
            &mut self.say_multi,
            &mut self.say_release,
            &mut self.say_drag_end,
            &mut self.say_select_end,
            &mut self.say_drag_pause,
            &mut self.say_select_pause,
            &mut self.say_scroll_up,
            &mut self.say_scroll_down,
            &mut self.say_scroll_end,
            &mut self.say_soft_shake,
            &mut self.say_hard_shake,
            &mut self.say_text,
            &mut self.say_move,
            &mut self.say_walk,
            &mut self.say_turn,
            &mut self.say_brake,
            &mut self.say_reposition,
            &mut self.say_lie,
            &mut self.say_stretch,
            &mut self.say_wait_end,
            &mut self.say_edge,
            &mut self.say_resize,
            &mut self.say_forbidden,
            &mut self.say_link,
            &mut self.say_volume_up,
            &mut self.say_volume_down,
            &mut self.say_mute,
            &mut self.say_unmute,
        ] {
            line.retain(|c| !c.is_control());
            *line = line.trim().chars().take(8).collect();
        }
        if !matches!(self.cursor.as_str(), "native" | "ring" | "dot" | "yarn") {
            self.cursor = "ring".into();
        }
        self.cursor_radius = self.cursor_radius.clamp(2., 24.);
        self.yarn_model.validate();
        self.toy_count = self.toy_count.clamp(1, 24);
        self.toy_size = self.toy_size.clamp(5., 50.);
        self.toy_slots.truncate(self.toy_count as usize);
        for slot in &mut self.toy_slots {
            slot.size = slot.size.clamp(5., 50.);
        }
        self.toy_inertia = self.toy_inertia.clamp(0.3, 3.);
        self.toy_watch_s = self.toy_watch_s.clamp(0.15, 2.);
        self.toy_idle_s = self.toy_idle_s.clamp(1., 90.);
        self.toy_interest = self.toy_interest.clamp(0., 100.);
        self.toy_quit_chance = self.toy_quit_chance.clamp(0., 100.);
        self.toy_keep_chance = self.toy_keep_chance.clamp(0., 100.);
        self.toy_fetch_rounds = self.toy_fetch_rounds.clamp(1, 12);
        self.toy_rest_seconds = self.toy_rest_seconds.clamp(3., 120.);
        self.parked_idle_variation = self.parked_idle_variation.clamp(0., 45.);
        self.toy_tease_chance = self.toy_tease_chance.clamp(0., 100.);
        self.toy_tease_tries = self.toy_tease_tries.clamp(1, 5);
        self.toy_tease_seconds = self.toy_tease_seconds.clamp(2., 20.);
        self.toy_delivery = self.toy_delivery.clamp(0., 100.);
        self.toy_push_seconds = self.toy_push_seconds.clamp(3., 180.);
        self.toy_reverse_chance = self.toy_reverse_chance.clamp(0., 100.);
        self.toy_miss_chance = self.toy_miss_chance.clamp(0., 100.);
        self.parked_sleep_s = self.parked_sleep_s.clamp(3., 1800.);
        self.parked_wake_chance = self.parked_wake_chance.clamp(0., 100.);
        self.toy_push_weight = self.toy_push_weight.clamp(0., 100.);
        self.toy_bat_weight = self.toy_bat_weight.clamp(0., 100.);
        self.toy_hunt_weight = self.toy_hunt_weight.clamp(0., 100.);
        self.toy_hunt_rounds = self.toy_hunt_rounds.clamp(1, 6);
        self.toy_tidy_weight = self.toy_tidy_weight.clamp(0., 100.);
        self.toy_corner = self.toy_corner.clamp(0, 4);
        self.toy_wait_s = self.toy_wait_s.clamp(1., 30.);
        self.toy_wait_pose = self.toy_wait_pose.min(3);
        self.toy_push_route = self.toy_push_route.min(3);
        self.pickup_delay = self.pickup_delay.clamp(0.12, 1.2);
        self.activity_fence.retain(|area| area.valid());
        self.activity_fence.truncate(32);
        self.fence_enabled &= !self.activity_fence.is_empty();
        self.roam_interest = self.roam_interest.min(3);
        self.roam_screen_gap = self.roam_screen_gap.clamp(64., 480.);
        self.roam_interval = self.roam_interval.clamp(4., 90.);
        self.toy_tries = self.toy_tries.clamp(1, 5);
        self.toy_run_weight = self.toy_run_weight.clamp(0., 100.);
        self.toy_dash_weight = self.toy_dash_weight.clamp(0., 100.);
        self.toy_portal_weight = self.toy_portal_weight.clamp(0., 100.);
        self.toy_message = self
            .toy_message
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(8)
            .collect();
        self.walk_speed = self.walk_speed.clamp(3.0, 100.0);
        self.run_speed = self.run_speed.clamp(60.0, 600.0);
        self.reverse_px = self.reverse_px.clamp(4.0, 55.0);
        self.turn_rate = self.turn_rate.clamp(0.4, 2.0);
        self.return_delay = self.return_delay.clamp(0.0, 3.0);
        self.resume_turn_px = self.resume_turn_px.clamp(0., 12.);
        self.resume_hold_s = self.resume_hold_s.clamp(0., 0.5);
        self.click_speed = self.click_speed.clamp(0.5, 2.0);
        self.hold_delay = self.hold_delay.clamp(0.12, 1.0);
        self.long_press = self.long_press.clamp(0.12, 2.);
        self.impact_ms = self.impact_ms.clamp(50., 300.);
        self.sharp_turn_deg = self.sharp_turn_deg.clamp(45., 175.);
        self.sharp_turn_gap = self.sharp_turn_gap.clamp(0., 1.);
        self.brake_speed = self.brake_speed.clamp(80., 2000.);
        self.stop_delay = self.stop_delay.clamp(0.05, 0.5);
        self.combo_speed = self.combo_speed.clamp(1., 3.);
        self.chord_ms = self.chord_ms.min(150);
        self.drag_px = self.drag_px.clamp(2.0, 40.0);
        self.drag_reach = self.drag_reach.clamp(0., 1.);
        self.drag_rebound = self.drag_rebound.clamp(0., 1.);
        self.drag_close = self.drag_close.clamp(0., 1.);
        self.drag_tail = self.drag_tail.clamp(0., 2.);
        self.select_px = self.select_px.clamp(1.0, 20.0);
        self.selection_tail = self.selection_tail.clamp(0., 2.);
        self.drag_pause_s = self.drag_pause_s.clamp(0.1, 3.);
        self.release_px = self.release_px.clamp(0., 60.);
        self.drag_resume_px = self.drag_resume_px.clamp(0., 60.);
        self.scroll_turns = self.scroll_turns.clamp(1, 5);
        self.scroll_speed = self.scroll_speed.clamp(0.5, 2.0);
        self.scroll_tail = self.scroll_tail.clamp(0.05, 0.5);
        self.scroll_stop_s = self.scroll_stop_s.clamp(0., 1.);
        self.shake_px = self.shake_px.clamp(6.0, 60.0);
        self.spin_px = self.spin_px.clamp(25.0, 180.0);
        self.shake_window = self.shake_window.clamp(0.3, 2.0);
        self.spin_speed = self.spin_speed.clamp(300.0, 4000.0);
        self.stretch_s = self.stretch_s.clamp(1.4, 5.6);
        self.sleep_blend_s = self.sleep_blend_s.clamp(0.5, 3.0);
        self.wake_px = self.wake_px.clamp(1.0, 50.0);
        self.wake_s = self.wake_s.clamp(1.4, 5.6);
        self.nap_after = self.nap_after.clamp(3., 20.);
        self.move_px = self.move_px.clamp(0., 12.);
        self.sit_move_px = self.sit_move_px.clamp(0., 25.);
        self.nap_cancel = self.nap_cancel.clamp(0.25, 5.);
        self.groom_delay = self.groom_delay.clamp(0., 25.);
        self.groom_s = self.groom_s.clamp(0.8, 4.0);
        self.sleep_breath_s = self.sleep_breath_s.clamp(2., 8.);
        self.blink_min_s = self.blink_min_s.clamp(0.5, 30.);
        self.blink_max_s = self.blink_max_s.clamp(self.blink_min_s, 30.);
        self.blink_s = self.blink_s.clamp(0.12, 0.32);
        self.ear_min_s = self.ear_min_s.clamp(0.5, 30.);
        self.ear_max_s = self.ear_max_s.clamp(self.ear_min_s, 30.);
        self.awake_breath_s = self.awake_breath_s.clamp(1.5, 8.);
        self.idle_sway = self.idle_sway.clamp(0., 2.);
        self.tail_sway = self.tail_sway.clamp(0., 2.);
        self.sleep_z_s = self.sleep_z_s.clamp(1.5, 8.);
        self.sleep_return_s = self.sleep_return_s.clamp(0., 0.5);
        self.doze_delay = self.doze_delay.clamp(0., 60.);
        self.doze_s = self.doze_s.clamp(1.0, 20.0);
        self.combo_ms = self.combo_ms.clamp(80., 800.);
        self.edge_range = self.edge_range.clamp(0.5, 2.);
        self.edge_glide = self.edge_glide.clamp(0., 1.);
        self.corner_arc = self.corner_arc.clamp(0., 1.);
        self.corner_min = self.corner_min.clamp(0.5, 3.);
        self.edge_fold_s = self.edge_fold_s.clamp(0.15, 1.);
        self.edge_swing_s = self.edge_swing_s.clamp(0.2, 1.5);
        self.dash_min = self.dash_min.clamp(240., 1200.);
        self.dash_trigger = self.dash_trigger.clamp(120., 8000.);
        self.dash_stride = self.dash_stride.clamp(100., 640.);
        self.dash_brake = self.dash_brake.clamp(0.12, 0.5);
        self.portal_min = self.portal_min.clamp(480., 2400.);
        self.dash_speed = self.dash_speed.clamp(0.75, 1.5);
        // Only enabled actions compete for the same gesture or time slot.
        // Keep dormant thresholds intact when the tray saves the profile.
        // A decimal boundary entered in the panel (e.g. 1.57 and 2.07)
        // can round one f32 step apart after adding the required gap.
        let at_least = |value: f32, min: f32| {
            if value.next_up() < min { min } else { value }
        };
        if self.walk && self.run {
            self.run_speed = at_least(self.run_speed, self.walk_speed + 1.);
        }
        if self.run && self.dash {
            self.dash_trigger = at_least(self.dash_trigger, self.run_speed + 1.);
        }
        if self.soft_shake && self.hard_shake {
            self.spin_px = at_least(self.spin_px, self.shake_px + 1.);
        }
        self.validate_rest_times();
        self
    }
    pub(crate) fn validate_rest_times(&mut self) {
        self.sit_after = self.sit_after.clamp(1., 60.);
        self.stretch_after = self.stretch_after.clamp(2., 120.);
        self.lie_after = self.lie_after.clamp(3., 180.);
        self.sleep_after = self.sleep_after.clamp(4., 600.);
        let mut next = 0.;
        for (enabled, time) in [
            (self.sit, &mut self.sit_after),
            (self.stretch, &mut self.stretch_after),
            (self.lie, &mut self.lie_after),
            (self.sleep, &mut self.sleep_after),
        ] {
            if enabled {
                if time.next_up() < next {
                    *time = next;
                }
                next = *time + 0.5;
            }
        }
    }
    fn from_profile(text: &str) -> Option<Self> {
        let text = text.trim_start_matches('\u{feff}');
        let mut cfg = serde_json::from_str::<Self>(text).ok()?;
        if !text.contains("\"hotkeys\"") {
            cfg.hotkeys = crate::controls::default_keys();
        } else if !text.contains("\"hotkeys_version\"") {
            crate::controls::migrate_visibility(&mut cfg.hotkeys);
        }
        if cfg.hotkeys_version < 2 || !text.contains("\"hotkeys_version\"") {
            crate::controls::migrate_chalk(&mut cfg.hotkeys);
            cfg.hotkeys_version = 2;
        }
        // Older panels wrote all defaults to disk. Migrate just the legacy
        // default, keeping custom labels and explicit edits in newer files.
        if cfg.toy_message == "喵，再丢一次" && !text.contains("\"toy_hunt_rounds\"") {
            cfg.toy_message = Self::default().toy_message;
        }
        Some(cfg.validated())
    }
    pub fn load_or_desktop() -> Self {
        let path = profile_path();
        let mut profile = fs::metadata(&path)
            .ok()
            .filter(|m| m.len() <= PROFILE_LIMIT)
            .and_then(|_| fs::read_to_string(&path).ok())
            .and_then(|text| Self::from_profile(&text))
            .unwrap_or_else(Self::desktop);
        // Present a numeric slider value even for pre-slider profiles.
        profile.size_points = profile.base_points();
        profile
    }
    pub fn save_to(&self, path: &std::path::Path) -> Result<Vec<u8>, String> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = fs::create_dir_all(parent);
        }
        let temp = path.with_file_name(format!("settings.{}.tmp", std::process::id()));
        let json = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        if let Err(e) = fs::write(&temp, &json).and_then(|_| fs::rename(&temp, path)) {
            let _ = fs::remove_file(&temp);
            return Err(format!("设置保存失败，当前选择仍在本次运行生效。{e}"));
        }
        Ok(json)
    }
    pub fn save(&self) -> Result<(), String> {
        self.save_to(&profile_path()).map(|_| ())
    }
}
pub struct Watch {
    next: Instant,
    snapshot: String,
    modified: Option<SystemTime>,
}
impl Watch {
    pub fn new() -> Self {
        Self {
            next: Instant::now(),
            snapshot: String::new(),
            modified: None,
        }
    }
    pub fn read(&mut self) -> Option<Settings> {
        let now = Instant::now();
        if now < self.next {
            return None;
        }
        self.next = now + Duration::from_millis(260);
        self.read_at(&profile_path())
    }
    pub fn latest_or(&mut self, current: &Settings) -> Settings {
        self.read_at(&profile_path())
            .unwrap_or_else(|| current.clone())
    }
    pub fn save(&mut self, settings: &Settings) -> Result<(), String> {
        let path = profile_path();
        let json = settings.save_to(&path)?;
        if let Ok(text) = String::from_utf8(json) {
            self.snapshot = text;
            self.modified = fs::metadata(&path).ok().and_then(|m| m.modified().ok());
        }
        Ok(())
    }
    fn read_at(&mut self, path: &std::path::Path) -> Option<Settings> {
        let meta = fs::metadata(path).ok()?;
        if meta.len() > PROFILE_LIMIT {
            return None;
        }
        let modified = meta.modified().ok();
        let text = fs::read_to_string(path).ok()?;
        // Reapplying the same profile in the panel must also undo any
        // temporary skin selection made with the playground's arrow keys.
        if self.snapshot == text && self.modified == modified {
            return None;
        }
        let value = Settings::from_profile(&text)?;
        self.snapshot = text;
        self.modified = modified;
        Some(value)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migrate_visibility_once_without_reclaiming_cleared_or_occupied_chords() {
        let chord = "Control+Alt+Shift+KeyH";
        let mut old = Settings::from_profile(r#"{"hotkeys":{"follow":"Alt+KeyF"}}"#).unwrap();
        assert_eq!(old.hotkeys["visible"], chord);
        assert_eq!(old.hotkeys["follow"], "Alt+KeyF");
        old.hotkeys.remove("visible");
        let saved = serde_json::to_string(&old).unwrap();
        assert!(
            !Settings::from_profile(&saved)
                .unwrap()
                .hotkeys
                .contains_key("visible")
        );
        let occupied =
            Settings::from_profile(r#"{"hotkeys":{"follow":"Alt+Shift+Control+KeyH"}}"#).unwrap();
        assert!(!occupied.hotkeys.contains_key("visible"));
        let custom = Settings::from_profile(r#"{"hotkeys":{"visible":"Control+KeyV"}}"#).unwrap();
        assert_eq!(custom.hotkeys["visible"], "Control+KeyV");
    }

    #[test]
    fn old_profiles_gain_chalk_keys_without_losing_custom_bindings() {
        let mut old=Settings::from_profile(r#"{"hotkeys_version":1,"hotkeys":{"follow":"Alt+Shift+Control+KeyC","undo_chalk":"Control+KeyY"}}"#).unwrap();
        assert!(!old.hotkeys.contains_key("chalk"));
        assert_eq!(old.hotkeys["follow"], "Alt+Shift+Control+KeyC");
        assert_eq!(old.hotkeys["undo_chalk"], "Control+KeyY");
        assert_eq!(old.hotkeys["clear_chalk"], "Control+Alt+Shift+KeyE");
        assert_eq!(old.hotkeys_version, 2);
        old.hotkeys.clear();
        let saved = serde_json::to_string(&old).unwrap();
        assert!(Settings::from_profile(&saved).unwrap().hotkeys.is_empty());
        let defaults = crate::controls::default_keys();
        assert_eq!(defaults["chalk"], "Control+Alt+Shift+KeyC");
        crate::controls::validate(&defaults).unwrap();
    }

    #[test]
    fn applying_identical_settings_again_restores_the_panel_skin_once() {
        let path =
            std::env::temp_dir().join(format!("MiaoStep-reapply-{}.json", std::process::id()));
        let file = fs::File::options()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        use std::io::Write;
        (&file)
            .write_all(r#"{"skin":"小黑喵"}"#.as_bytes())
            .unwrap();
        let mut watch = Watch::new();
        let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        file.set_modified(stamp).unwrap();
        assert_eq!(watch.read_at(&path).unwrap().skin, "小黑喵");
        assert!(watch.read_at(&path).is_none());
        file.set_modified(stamp + Duration::from_secs(2)).unwrap();
        assert_eq!(watch.read_at(&path).unwrap().skin, "小黑喵");
        assert!(watch.read_at(&path).is_none());
        drop(file);
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn small_restart_settings_accept_old_profiles_and_clamp_their_own_ranges() {
        let old: Settings = serde_json::from_str(r#"{"turn_rate":1.25,"move_px":1.5}"#).unwrap();
        assert_eq!((old.resume_turn_px, old.resume_hold_s), (3.5, 0.18));
        for (distance, hold, wanted) in [
            (-0.1, 1., (0., 0.5)),
            (13., -1., (12., 0.)),
            (6.5, 0.24, (6.5, 0.24)),
        ] {
            let cfg = Settings {
                resume_turn_px: distance,
                resume_hold_s: hold,
                ..old.clone()
            }
            .validated();
            assert_eq!((cfg.resume_turn_px, cfg.resume_hold_s), wanted);
            assert_eq!((cfg.turn_rate, cfg.move_px), (1.25, 1.5));
        }
    }

    #[test]
    fn desktop_tracking_settings_round_trip_and_bound_old_profiles() {
        let profile=serde_json::from_str::<Settings>(r#"{"follow_ms":84,"follow_speed":2,"follow_gap":300,"follow_position":5,"home_speed":20}"#).unwrap().validated();
        assert_eq!(profile.follow_delay(), 42);
        assert_eq!(
            (
                profile.follow_gap,
                profile.follow_position,
                profile.home_speed
            ),
            (160., 5, 60.)
        );
        let saved = serde_json::to_string(&profile).unwrap();
        let loaded = serde_json::from_str::<Settings>(&saved)
            .unwrap()
            .validated();
        assert_eq!(loaded, profile);
        assert_eq!(loaded.follow_ms, 84);
    }

    #[test]
    fn leap_controls_load_old_profiles_and_preserve_disabled_thresholds() {
        let old: Settings = serde_json::from_str(r#"{"dash_min":520,"dash_speed":1.3}"#).unwrap();
        assert_eq!(
            (
                old.dash_min,
                old.dash_speed,
                old.dash_trigger,
                old.dash_stride,
                old.dash_brake
            ),
            (520., 1.3, 1200., 320., 0.20)
        );
        let mut s = Settings {
            run_speed: 395.,
            dash_trigger: 155.,
            dash_stride: 12.,
            dash_brake: 2.,
            dash: false,
            ..old
        }
        .validated();
        assert_eq!(
            (s.dash_trigger, s.dash_stride, s.dash_brake),
            (155., 100., 0.50)
        );
        s.dash = true;
        let saved = s.validated();
        assert_eq!(saved.dash_trigger, 396.);
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(restored.validated(), saved);
    }

    #[test]
    fn jump_and_portal_are_opt_in_and_preserve_saved_choices() {
        let fresh = Settings::desktop();
        assert!(!fresh.dash && !fresh.portal);
        for (json, expected) in [
            (r#"{}"#, (false, false)),
            (r#"{"dash":true}"#, (true, false)),
            (r#"{"portal":true}"#, (false, true)),
            (r#"{"dash":true,"portal":true}"#, (true, true)),
        ] {
            let s = serde_json::from_str::<Settings>(json).unwrap().validated();
            assert_eq!((s.dash, s.portal), expected);
        }
    }

    #[test]
    fn panel_and_motion_defaults_match() {
        let defaults: Settings = serde_json::from_str(include_str!("../defaults.json")).unwrap();
        // Deserializing a partial file can silently fill in missing controls.
        // Check the panel's real key set before comparing validated values.
        let panel: serde_json::Value =
            serde_json::from_str(include_str!("../defaults.json")).unwrap();
        let engine = serde_json::to_value(Settings::desktop()).unwrap();
        let fields = |v: &serde_json::Value| {
            v.as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(fields(&panel), fields(&engine));
        assert_eq!(defaults.validated(), Settings::desktop());
        assert_eq!(
            serde_json::from_str::<Settings>("{}").unwrap(),
            Settings::default()
        );
    }
    #[test]
    fn drag_pose_controls_are_independent_and_default_to_full_strength() {
        let old: Settings = serde_json::from_str(r#"{"drag_px":9,"drag_tail":0.35}"#).unwrap();
        let pose = |s: &Settings| (s.drag_reach, s.drag_rebound, s.drag_close);
        assert_eq!(pose(&old), (1., 1., 1.));
        for (reach, rebound, close, expected) in [
            (-1., 1.5, 0.45, (0., 1., 0.45)),
            (0.35, -0.2, 2., (0.35, 0., 1.)),
            (1.5, 0.65, -1., (1., 0.65, 0.)),
        ] {
            let s = Settings {
                drag_reach: reach,
                drag_rebound: rebound,
                drag_close: close,
                ..old.clone()
            }
            .validated();
            assert_eq!(pose(&s), expected);
            assert_eq!((s.drag_px, s.drag_tail), (9., 0.35));
        }
    }
    #[test]
    fn resume_and_sleep_delay_are_independent_of_release_and_sleep_effects() {
        let old = serde_json::from_str::<Settings>(
            r#"{"release_px":1.5,"sleep_z_s":4.25,"skin":"芝麻酥喵","say_drag":"跟上"}"#,
        )
        .unwrap()
        .validated();
        assert_eq!((old.drag_resume_px, old.sleep_return_s), (12., 0.12));
        for (distance, delay, expected) in [
            (-1., -1., (0., 0.)),
            (0., 0.5, (0., 0.5)),
            (23.5, 0.09, (23.5, 0.09)),
            (64., 1., (60., 0.5)),
        ] {
            let s = Settings {
                drag_resume_px: distance,
                sleep_return_s: delay,
                ..old.clone()
            }
            .validated();
            assert_eq!((s.drag_resume_px, s.sleep_return_s), expected);
            assert_eq!((s.release_px, s.sleep_z_s), (1.5, 4.25));
            assert_eq!((s.skin.as_str(), s.say_drag.as_str()), ("芝麻酥喵", "跟上"));
            let bytes = serde_json::to_vec(&s).unwrap();
            assert_eq!(
                serde_json::from_slice::<Settings>(&bytes)
                    .unwrap()
                    .validated(),
                s
            );
        }
    }
    #[test]
    fn resize_and_forbidden_poses_are_independent_in_older_profiles() {
        for (json, resize, forbidden) in [
            (r#"{"loading":false}"#, true, true),
            (r#"{"resize_pose":false}"#, false, true),
            (r#"{"forbidden_pose":false}"#, true, false),
            (
                r#"{"resize_pose":false,"forbidden_pose":false}"#,
                false,
                false,
            ),
        ] {
            let profile = serde_json::from_str::<Settings>(json).unwrap().validated();
            assert_eq!(
                (profile.resize_pose, profile.forbidden_pose),
                (resize, forbidden)
            );
            let saved = serde_json::to_value(&profile).unwrap();
            assert_eq!(saved["resize_pose"], resize);
            assert_eq!(saved["forbidden_pose"], forbidden);
        }
    }
    #[test]
    fn older_profiles_enable_new_behaviours_and_bound_backsteps() {
        let old: Settings = serde_json::from_str(r#"{"run":false}"#).unwrap();
        assert!(!old.run && old.backstep && old.reposition && old.sleep_fx && old.idle_fx);
        assert_eq!(old.reverse_px, 18.);
        for (reverse_px, expected) in [(-5., 4.), (9.5, 9.5), (82., 55.)] {
            let profile = Settings {
                reverse_px,
                ..old.clone()
            };
            assert_eq!(profile.validated().reverse_px, expected);
        }
    }
    #[test]
    fn play_variation_and_teasing_use_persistent_limits() {
        let cfg = Settings::from_profile(
            r#"{"toy_tease_chance":222,"toy_tease_tries":0,"toy_tease_seconds":99,
            "toy_quit_chance":-1,"toy_keep_chance":170,"toy_fetch_rounds":36,"toy_rest_seconds":-5,
            "toy_wait_pose":4,"toy_push_route":3,"parked_idle_variation":52,"pickup_delay":0.01}"#,
        )
        .unwrap();
        assert_eq!(
            (
                cfg.toy_tease_chance,
                cfg.toy_tease_tries,
                cfg.toy_tease_seconds
            ),
            (100., 1, 20.)
        );
        assert_eq!(
            (
                cfg.toy_quit_chance,
                cfg.toy_keep_chance,
                cfg.toy_fetch_rounds,
                cfg.toy_rest_seconds
            ),
            (0., 100., 12, 3.)
        );
        assert_eq!(
            (
                cfg.toy_wait_pose,
                cfg.toy_push_route,
                cfg.parked_idle_variation,
                cfg.pickup_delay
            ),
            (3, 3, 45., 0.12)
        );
        assert_eq!(
            Settings::from_profile(&serde_json::to_string(&cfg).unwrap()).unwrap(),
            cfg
        );
    }

    #[test]
    fn new_play_and_parked_sleep_controls_are_bounded_and_persist() {
        let cfg = Settings::from_profile(
            r#"{"toy_push_seconds":1,"toy_push_forever":true,
            "toy_reverse_chance":130,"toy_miss_chance":-5,"parked_sleep_s":5000,
            "parked_pat":false,"parked_wake_chance":104,"parked_tail_reply":false}"#,
        )
        .unwrap();
        assert_eq!(
            (
                cfg.toy_push_seconds,
                cfg.toy_reverse_chance,
                cfg.toy_miss_chance
            ),
            (3., 100., 0.)
        );
        assert_eq!((cfg.parked_sleep_s, cfg.parked_wake_chance), (1800., 100.));
        assert!(cfg.toy_push_forever && !cfg.parked_pat && !cfg.parked_tail_reply);
        assert_eq!(
            Settings::from_profile(&serde_json::to_string(&cfg).unwrap()).unwrap(),
            cfg
        );
    }

    #[test]
    fn only_legacy_default_invites_change_and_solo_controls_round_trip() {
        for (json, expected) in [
            (r#"{}"#, "mewo"),
            (r#"{"toy_message":"喵，再丢一次"}"#, "mewo"),
            (r#"{"toy_message":"我来接！"}"#, "我来接！"),
            (
                r#"{"toy_message":"喵，再丢一次","toy_hunt_rounds":3}"#,
                "喵，再丢一次",
            ),
        ] {
            assert_eq!(Settings::from_profile(json).unwrap().toy_message, expected);
        }
        let cfg = Settings::from_profile(
            r#"{"toy_tidy_weight":106,"toy_corner":9,"toy_hunt_rounds":0,"toy_bat":false}"#,
        )
        .unwrap();
        assert_eq!(
            (
                cfg.toy_corner,
                cfg.toy_hunt_rounds,
                cfg.toy_tidy_weight,
                cfg.toy_bat
            ),
            (4, 1, 100., false)
        );
        assert_eq!(
            Settings::from_profile(&serde_json::to_string(&cfg).unwrap()).unwrap(),
            cfg
        );
    }

    #[test]
    fn toy_preferences_round_trip_and_clamp_without_changing_global_actions() {
        let s:Settings=serde_json::from_str(r#"{"toy_watch_s":0.001,"toy_wait_s":200,"toy_interest":-30,
            "toy_delivery":126,"toy_tries":11,"toy_meow":false,"toy_message":"  一二三四五六七八九  ",
            "toy_portal_weight":999,"portal":false,"toy_dash_weight":0,"dash":true}"#).unwrap();
        let s = s.validated();
        assert_eq!(
            (
                s.toy_watch_s,
                s.toy_wait_s,
                s.toy_interest,
                s.toy_delivery,
                s.toy_tries
            ),
            (0.15, 30., 0., 100., 5)
        );
        assert_eq!(s.toy_message, "一二三四五六七八");
        assert!(s.toy_no_wake && !s.toy_meow && s.toy_bubble);
        assert!(s.dash && s.toy_dash_weight == 0. && !s.portal && s.toy_portal_weight == 100.);
        assert_eq!(
            serde_json::from_slice::<Settings>(&serde_json::to_vec(&s).unwrap()).unwrap(),
            s
        );
    }

    #[test]
    fn bubble_text_keeps_eight_unicode_characters() {
        let profile: Settings =
            serde_json::from_str(r#"{"bubble_text":"  喵\n🐾AB中文CDE  "}"#).unwrap();
        assert!(profile.bubble);
        assert_eq!(profile.validated().bubble_text, "喵🐾AB中文CD");
        assert!(Settings::default().bubble_text.is_empty());
    }
    #[test]
    fn extra_event_labels_are_opt_in_and_bounded() {
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        let mut count = 0;
        for (k, s) in v.as_object_mut().unwrap() {
            if k.starts_with("say_") && k != "say_seconds" {
                assert_eq!(s, "");
                *s = serde_json::json!("  好\n🐱再退一步就转身啦  ");
                count += 1;
            }
        }
        assert_eq!(count, 48);
        v["say_seconds"] = serde_json::json!(10);
        let checked = serde_json::from_value::<Settings>(v).unwrap().validated();
        assert_eq!(checked.say_seconds, 3.);
        let out = serde_json::to_value(checked).unwrap();
        for (k, s) in out.as_object().unwrap() {
            if k.starts_with("say_") && k != "say_seconds" {
                assert_eq!(s, "好🐱再退一步就转");
            }
        }
    }
    #[test]
    fn disabled_thresholds_neither_delay_other_actions_nor_change_on_save() {
        for (first, second) in [(false, false), (false, true), (true, false), (true, true)] {
            let s = Settings {
                walk: first,
                run: second,
                walk_speed: 100.,
                run_speed: 60.,
                soft_shake: first,
                hard_shake: second,
                shake_px: 60.,
                spin_px: 25.,
                ..Settings::default()
            }
            .validated();
            let pair = if first && second {
                (101., 61.)
            } else {
                (60., 25.)
            };
            assert_eq!((s.run_speed, s.spin_px), pair);
        }
        for mask in 0..16 {
            let s = Settings {
                sit: mask & 1 != 0,
                stretch: mask & 2 != 0,
                lie: mask & 4 != 0,
                sleep: mask & 8 != 0,
                sit_after: 60.,
                stretch_after: 30.,
                lie_after: 15.,
                sleep_after: 4.,
                ..Settings::default()
            }
            .validated();
            let mut last: f32 = 0.;
            for (bit, value, original) in [
                (1, s.sit_after, 60.),
                (2, s.stretch_after, 30.),
                (4, s.lie_after, 15.),
                (8, s.sleep_after, 4.),
            ] {
                if mask & bit != 0 {
                    assert_eq!(value, (last + 0.5).max(original));
                    last = value;
                } else {
                    assert_eq!(value, original);
                }
            }
            assert_eq!(s.clone().validated(), s);
        }
    }
    #[test]
    fn legacy_sizes_keep_their_platform_dimensions_until_a_size_is_chosen() {
        let legacy = if cfg!(windows) { [112, 152, 192] } else { [152, 190, 224] };
        for (i, old) in legacy.into_iter().enumerate() {
            let mut profile = serde_json::from_value::<Settings>(serde_json::json!({"size": i}))
                .unwrap().validated();
            assert!(!profile.auto_size);
            assert_eq!(profile.base_points(), old);
            assert_eq!(profile.pet_opacity, 100);
            profile.choose_size(0);
            assert!(profile.auto_size);
            assert_eq!(profile.canvas_target(1080.), old as f32);
            profile.choose_size(67);
            assert!(!profile.auto_size);
            assert_eq!(profile.canvas_target(820.), 67.);
            profile.choose_size(0);
            assert_eq!(profile.canvas_target(820.), 51.);
        }
        let mut fresh = Settings::desktop();
        assert_eq!(fresh.canvas_target(0.), 112.);
        assert_eq!(fresh.canvas_target(360.), 48.);
        assert_eq!(fresh.canvas_target(4320.), 256.);
        fresh.pet_opacity = 222;
        fresh.size_points = 544;
        let clean = fresh.validated();
        assert_eq!((clean.size_points, clean.pet_opacity), (256, 100));
    }

    #[test]
    fn exact_decimal_gaps_from_the_panel_survive_tray_roundtrips() {
        let profile = Settings {
            walk_speed: 63.02,
            run_speed: 64.02,
            sit_after: 1.57,
            stretch_after: 2.07,
            ..Settings::default()
        };
        let saved = serde_json::to_vec(&profile.clone().validated()).unwrap();
        assert_eq!(serde_json::from_slice::<Settings>(&saved).unwrap(), profile);
    }
    #[test]
    fn wheel_turns_default_for_existing_profiles_and_round_trip_as_an_integer() {
        for (text, expected) in [
            (r#"{}"#, 1),
            (r#"{"scroll_turns":0}"#, 1),
            (r#"{"scroll_turns":3.0}"#, 3),
            (r#"{"scroll_turns":20}"#, 5),
        ] {
            let cfg = serde_json::from_str::<Settings>(text).unwrap().validated();
            assert_eq!(cfg.scroll_turns, expected);
            assert_eq!(
                serde_json::to_value(cfg).unwrap()["scroll_turns"].as_u64(),
                Some(expected as u64)
            );
        }
    }

    #[test]
    fn decimal_notation_for_integer_controls_keeps_the_entire_profile_live() {
        let s: Settings = serde_json::from_str(
            r#"{"size":1.0,"fps":120.0,"follow_ms":99.5,"chord_ms":64.5,"skin":"阿喵","say_click":"拍拍"}"#,
        )
        .unwrap();
        assert_eq!((s.size, s.fps, s.follow_ms, s.chord_ms), (1, 120, 100, 64));
        assert_eq!((s.skin.as_str(), s.say_click.as_str()), ("阿喵", "拍拍"));
        let json = serde_json::to_value(s).unwrap();
        for k in ["size", "fps", "follow_ms", "chord_ms"] {
            assert!(json[k].is_u64());
        }
        let s = serde_json::from_str::<Settings>(
            r#"{"size":3.4,"fps":-1,"follow_ms":200.0,"chord_ms":-0.8}"#,
        )
        .unwrap()
        .validated();
        assert_eq!((s.size, s.fps, s.follow_ms, s.chord_ms), (2, 30, 140, 0));
    }
    #[test]
    fn partial_settings_keep_safe_intervals() {
        let s = serde_json::from_str::<Settings>(
            r#"{"size":9,"cursor":"custom","fps":0,"scroll_speed":0,"sit_after":25,"lie_after":5}"#,
        )
        .unwrap()
        .validated();
        assert_eq!((s.size, s.fps, s.cursor.as_str()), (2, 30, "ring"));
        assert!(
            s.scroll_speed > 0. && s.sit_after < s.stretch_after && s.stretch_after < s.lie_after
        );
    }
}
