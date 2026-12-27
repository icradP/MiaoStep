// SPDX-License-Identifier: AGPL-3.0-only
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod atlas;
mod cat;
#[cfg(test)]
mod checks;
mod columbia;
mod follow;
mod fx;
#[cfg(any(test, all(target_os = "macos", feature = "macos-app")))]
mod macos;
mod model;
mod motion;
mod ornaments;
#[cfg(windows)]
mod playground;
mod pose;
mod preview;
mod raster;
mod settings;
mod skins;
#[cfg(windows)]
mod win;
use cat::Cat;
use model::Renderer;
#[cfg(test)]
use model::hotspot;
use std::path::Path;

struct Scene {
    motion: motion::Motion,
    profile: settings::Watch,
    render: Renderer,
    cats: Vec<Cat>,
    index: usize,
    time: f64,
    signature: f32,
    seat_age: f32,
    sleep_letters: f32,
    letter_phase: f64,
    hot: (u32, u32),
}
impl Scene {
    fn new() -> Self {
        let (cats, _) = cat::load(&cat::dir());
        Self {
            motion: motion::Motion::new(),
            profile: settings::Watch::new(),
            render: Renderer::new(),
            cats,
            index: 0,
            time: 0.,
            signature: 0.,
            seat_age: 0.,
            sleep_letters: 0.,
            letter_phase: 0.,
            hot: (0, 0),
        }
    }
    fn live() -> Self {
        let mut scene = Self::new();
        if !scene.poll_settings() {
            scene.select_configured();
        }
        scene
    }
    fn select_configured(&mut self) {
        let requested = &self.motion.settings.skin;
        // A newly imported file can sort before the bundled first skin.
        // Keep the tray label, saved profile and actual character in sync.
        self.select(
            self.cats
                .iter()
                .position(|c| c.name == *requested)
                .unwrap_or(self.index),
        );
    }
    fn poll_settings(&mut self) -> bool {
        let Some(s) = self.profile.read() else {
            return false;
        };
        self.apply_settings(s);
        true
    }
    fn apply_settings(&mut self, s: settings::Settings) {
        // The selected file can change without a name change. Check just
        // that file once per applied profile, never during ordinary frames.
        // A partial or invalid edit must not discard the last good skin.
        if let Some(active) = self.cats.iter_mut().find(|c| c.name == s.skin) {
            if let Some(path) = &active.source {
                match cat::read(path) {
                    Ok(fresh) if fresh.name == s.skin => *active = fresh,
                    Err(_) if path.exists() => (),
                    _ => self.reload(),
                }
            }
        } else {
            self.reload();
        }
        self.motion.apply_settings(s);
        self.select_configured();
    }
    fn names(&self) -> Vec<String> {
        self.cats.iter().map(|c| c.name.clone()).collect()
    }
    fn select(&mut self, i: usize) {
        if i < self.cats.len() {
            if self.index != i {
                self.signature = 0.;
                self.seat_age = 0.;
                self.render.flow = Default::default();
                self.render.gaze = Default::default();
                self.render.tail = Default::default();
            }
            self.index = i;
            self.motion.settings.skin.clone_from(&self.cats[i].name);
        }
    }
    fn current(&self) -> usize {
        self.index
    }
    fn reload(&mut self) {
        let (cats, err) = cat::load(&cat::dir());
        self.index = cats
            .iter()
            .position(|c| c.name == self.cats[self.index].name)
            .unwrap_or(0);
        self.cats = cats;
        self.motion
            .settings
            .skin
            .clone_from(&self.cats[self.index].name);
        if !err.is_empty() {
            alert(&err.join("\n"))
        }
    }
    fn context(&mut self, text: bool, loading: bool, volume: i32, ex: f32, ey: f32) {
        self.motion.context(text, loading, volume, ex, ey);
    }
    fn simulate(
        &mut self,
        dt: f32,
        dx: f32,
        dy: f32,
        buttons: u8,
        wheel: i32,
    ) -> (pose::Pose, f32, f32) {
        self.time += f64::from(dt);
        self.motion.directional_sit = self.cats[self.index].style == cat::Style::Columbia;
        let skin = &self.cats[self.index];
        self.motion.forepaw_radius = 17. + 3.6 * skin.paw;
        self.motion.cursor_zoom = skin.cursor_scale;
        let (mut p, yaw, spin) = self.motion.advance(dt, dx, dy, buttons, wheel);
        let fx = self.motion.effects;
        let cat = &self.cats[self.index];
        let cfg = &self.motion.settings;
        // Use a bounded phase. A live change of the cycle length should
        // only alter the spacing in time of subsequent letters.
        self.letter_phase =
            (self.letter_phase + f64::from(dt) / f64::from(cfg.sleep_z_s)).rem_euclid(1.);
        let rest = self.motion.rest_seconds();
        let letters = if cfg.sleep_fx {
            // On a short return at the rim the last bit of the curl
            // finishes before the first letter clears the ear.
            let start = if self.motion.returning_to_sleep() {
                0.6 + 0.34 * self.motion.top_reach()
            } else {
                0.6
            };
            crate::raster::smooth((fx.sleep - start) / (1. - start)) * (1. - fx.loading)
        } else {
            0.
        };
        self.sleep_letters += (letters - self.sleep_letters) * (1. - (-dt * 17.).exp());
        let sit_at = self.motion.sit_at();
        let can_sit = cfg.sit && self.motion.rest_visible() && fx.loading < 0.01;
        let until = self.motion.seated_until();
        if cat.style == cat::Style::Columbia {
            // Change only her joints. Steering and the planted paws keep the
            // same heading through the approach, sit and next movement.
            let age = rest - sit_at;
            if can_sit
                && fx.dizzy < 0.01
                && fx.meow < 0.01
                && until - sit_at >= 1.35
                && age >= -columbia::SIT_LEAD
                && rest < until
            {
                self.seat_age = age.max(0.);
                let ease_in = raster::smooth((age + columbia::SIT_LEAD) / 0.52);
                let ease_out = raster::smooth((until - rest) / 0.36);
                self.signature = (self.signature + dt * 3.5).min(ease_in * ease_out);
            } else {
                self.signature *= (-dt * 22.).exp();
            }
            if self.signature > 0.001 {
                let pose = columbia::sit(self.seat_age, self.time as f32);
                p = p.lerp(&pose, self.signature);
            }
            self.render.signature = self.signature * raster::smooth(self.seat_age / 0.46);
        } else {
            let signature_end = (sit_at + 2.05).min(until);
            let target = if cfg.signature
                && can_sit
                && !self.motion.over_text()
                && (sit_at + 0.45..signature_end).contains(&rest)
                && cat.style != cat::Style::Classic
            {
                1.
            } else {
                0.
            };
            self.signature += (target - self.signature)
                * (1. - (-dt * if target > 0. { 6.5 } else { 18. }).exp());
            if self.signature > 0.005 {
                let mut pose = skins::signature(cat.style, self.time as f32);
                pose.eye_open = p.eye_open;
                pose.look = p.look;
                p = p.lerp(&pose, self.signature);
            }
            self.render.signature = self.signature;
        }
        if cat.style == cat::Style::Columbia {
            self.render
                .flow
                .advance(&p, yaw, self.motion.travel_speed(), dt);
        }
        self.render
            .tail
            .advance(dt, self.motion.travel_velocity(), cfg.tail_sway);
        self.render.ball = self.motion.ball_rotation();
        self.render.meow = fx.meow;
        self.render.dizzy = fx.dizzy;
        (p, yaw, spin)
    }
    fn frame(&mut self, dt: f32, dx: f32, dy: f32, buttons: u8, wheel: i32, n: usize) -> Vec<u32> {
        let state = self.advance_frame(dt, dx, dy, buttons, wheel, n);
        self.paint_frame(state, n)
    }
    fn paint_frame(&mut self, state: (pose::Pose, f32, f32), n: usize) -> Vec<u32> {
        let mut pix = self.paint_body(state, n);
        let (amount, time) = self.dream();
        #[cfg(windows)]
        if amount > 0.01 {
            self.stationary_letters(&mut pix, n, amount, time);
        }
        #[cfg(not(windows))]
        if amount > 0.01 {
            let (x, y) = self.render.head_pos;
            let s = n as f32 / 190.;
            let side = if x < 148. * s { 1. } else { -1. };
            fx::letters(
                &mut pix,
                n,
                time,
                amount,
                pose::vec2(x + 20. * s * side, y - 16. * s),
                pose::vec2(x + 28. * s * side, y - 40. * s),
                0.,
            );
        }
        if let Some(impact) = self.motion.contact() {
            if let Some(hit) = self.render.strike {
                fx::paw_contact(&mut pix, n, hit, self.render.forepaws, impact);
            } else {
                fx::contact(
                    &mut pix,
                    n,
                    (self.hot.0 as i32, self.hot.1 as i32),
                    impact,
                    (0, 0, n as i32, n as i32),
                );
            }
        }
        if let Some(voice) = self.message() {
            voice.paint(&mut pix, n, false);
        }
        self.render.shade(&mut pix, (0, 0), |_, _| true);
        pix
    }
    fn dream(&self) -> (f32, f32) {
        let opacity = if self.sleep_letters > 0.01 {
            self.sleep_letters * (1. - self.message().map_or(0., |voice| voice.amount))
        } else {
            0.
        };
        (opacity, (3.4 * self.letter_phase) as f32)
    }
    fn message(&self) -> Option<fx::Message<'_>> {
        let motion = &self.motion;
        let open = motion.volume_open();
        let (text, amount, loud) =
            if motion.settings.bubble && motion.settings.volume && open > 0.01 {
                (motion.volume_caption(), open, motion.loud())
            } else {
                let (text, alpha) = motion.speech()?;
                if alpha <= 0.01 {
                    return None;
                }
                (text, alpha, true)
            };
        Some(fx::Message {
            head: self.render.head_pos,
            time: self.time as f32,
            amount,
            text,
            loud,
        })
    }
    // Only body and pose effects participate in the tracking spring.
    // Place the message after the actual screen and hotspot are known.
    #[cfg(windows)]
    fn body_frame(
        &mut self,
        dt: f32,
        dx: f32,
        dy: f32,
        buttons: u8,
        wheel: i32,
        n: usize,
    ) -> Vec<u32> {
        let state = self.advance_frame(dt, dx, dy, buttons, wheel, n);
        self.paint_body(state, n)
    }
    // Compute the current hotspot and spring before resolving the cursor
    // relative to the visible head. No simulation step is repeated to paint.
    fn advance_frame(
        &mut self,
        dt: f32,
        dx: f32,
        dy: f32,
        buttons: u8,
        wheel: i32,
        n: usize,
    ) -> (pose::Pose, f32, f32) {
        self.motion.set_scale(n as f32 / 190.);
        let state = self.simulate(dt, dx, dy, buttons, wheel);
        self.render.shadow_amount = self.motion.settings.shadow_strength;
        // A new stroke may interrupt a jump at its apex. Settle the
        // projected shadow over the remaining few frames on that path.
        self.render.flight = self.motion.flight().max(self.render.flight - dt * 14.);
        self.hot = self.motion.hotspot(n);
        state
    }
    fn paint_body(&mut self, (p, yaw, spin): (pose::Pose, f32, f32), n: usize) -> Vec<u32> {
        let fx = self.motion.effects;
        let mut pix = self.render.draw(
            &self.cats[self.index],
            &p,
            yaw,
            spin,
            self.time as f32,
            n,
            true,
            false,
        );
        let mut overlay = fx;
        // Floating letters get their own path once the body has been placed.
        overlay.sleep = 0.;
        if let Some(voice) = self.message() {
            overlay.loading *= 1. - voice.amount;
        }
        overlay.meow = 0.;
        fx::decorate(
            &mut pix,
            n,
            fx::Head::new(self.render.head_pos, &self.cats[self.index], &p, yaw),
            self.time as f32,
            overlay,
            "",
            false,
        );
        pix
    }
}
fn alert(s: &str) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::{Win32::UI::WindowsAndMessaging::*, w};
        let msg: Vec<u16> = s.encode_utf16().chain([0]).collect();
        MessageBoxW(
            std::ptr::null_mut(),
            msg.as_ptr(),
            w!("MiaoStep"),
            MB_OK | MB_ICONWARNING,
        );
    }
    #[cfg(not(windows))]
    eprintln!("{s}");
}
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--atlas") if args.len() == 3 => {
            atlas::write(Path::new(&args[1]), Path::new(&args[2]))
        }
        #[cfg(windows)]
        Some("--guard") => {
            if let Some(pid) = args.get(1).and_then(|s| s.parse().ok()) {
                win::guard(pid)
            }
            Ok(())
        }
        #[cfg(windows)]
        Some("--smoke") => win::run(true),
        #[cfg(windows)]
        Some("--replay") if args.len() == 2 => win::replay(Path::new(&args[1])),
        #[cfg(windows)]
        Some("--play") => playground::run(),
        Some("--demo" | "--poses" | "--icon" | "--test-motion") => preview::export(&args),
        Some("--sheet") if args.len() == 3 => {
            preview::sheet(&cat::read(Path::new(&args[1]))?, Path::new(&args[2]))
        }
        Some(arg) if arg.to_ascii_lowercase().ends_with(".json") => {
            let path = Path::new(arg);
            let file = path.with_extension("preview.bmp");
            preview::sheet(&cat::read(path)?, &file)?;
            #[cfg(windows)]
            unsafe {
                use windows_sys::{Win32::UI::Shell::ShellExecuteW, w};
                let p: Vec<u16> = file
                    .canonicalize()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .trim_start_matches(r"\\?\")
                    .encode_utf16()
                    .chain([0])
                    .collect();
                let null = std::ptr::null();
                ShellExecuteW(std::ptr::null_mut(), w!("open"), p.as_ptr(), null, null, 1);
            }
            Ok(())
        }
        #[cfg(all(target_os = "macos", feature = "macos-app"))]
        // Let AppKit preview a skin through its argument domain without
        // overwriting the selection saved from the menu.
        Some("-selectedSkin") if args.len() == 2 => macos::run(),
        #[cfg(all(target_os = "macos", feature = "macos-app"))]
        None | Some("--settings") => macos::run(),
        #[cfg(windows)]
        None => win::run(false),
        #[cfg(not(windows))]
        _ => Err("macOS 桌面模式请在项目目录运行 ./macos/build.sh。使用 --sheet <角色.json> <输出.bmp> 可预览角色。".into()),
        #[cfg(windows)]
        _ => Err("把角色 JSON 文件拖到 MiaoStep.exe 上生成预览图。".into()),
    }
}
fn main() {
    if let Err(e) = run() {
        #[cfg(windows)]
        if !std::env::args().nth(1).is_some_and(|a| a.starts_with("--")) {
            alert(&e)
        }
        eprintln!("{e}");
        std::process::exit(1)
    }
}
