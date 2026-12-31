// SPDX-License-Identifier: AGPL-3.0-only
//! Common shortcut names, physical key mapping and desktop commands.
use crate::{cat::Cat, settings::Settings};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

pub type Keys = BTreeMap<String, String>;
pub const FOLLOW: u32 = 1;
pub const VISIBLE: u32 = 2;
pub const PREVIOUS: u32 = 3;
pub const NEXT: u32 = 4;
pub const ADD_TOY: u32 = 5;
pub const REMOVE_TOY: u32 = 6;
pub const CLEAR_TOYS: u32 = 7;
pub const SHOW: u32 = 8;
pub const HIDE: u32 = 9;
pub const SETTINGS: u32 = 10;
pub const ROAM: u32 = 11;
pub const AUTOPLAY: u32 = 12;
pub const FETCH: u32 = 13;
pub const DRAWING: u32 = 14;
pub const BALL: u32 = 15;
pub const ACTIONS: u32 = 16;
pub const PUSH: u32 = 17;
pub const HUNT: u32 = 18;
pub const TIDY: u32 = 19;
pub const CHALK: u32 = 20;
pub const UNDO_CHALK: u32 = 21;
pub const CLEAR_CHALK: u32 = 22;
pub const SKIN: u32 = 100;
pub const MAX_BINDINGS: usize = COMMANDS.len() + 64;
pub const COMMANDS: [&str; 22] = [
    "follow",
    "visible",
    "previous",
    "next",
    "add_toy",
    "remove_toy",
    "clear_toys",
    "show",
    "hide",
    "settings",
    "roam",
    "autoplay",
    "fetch",
    "drawing",
    "ball",
    "actions",
    "push",
    "hunt",
    "tidy",
    "chalk",
    "undo_chalk",
    "clear_chalk",
];

const CHALK_KEYS: [(&str, &str); 3] = [
    ("chalk", "KeyC"),
    ("undo_chalk", "KeyZ"),
    ("clear_chalk", "KeyE"),
];

pub fn migrate_chalk(keys: &mut Keys) {
    for (name, key) in CHALK_KEYS {
        let default = format!("Control+Alt+Shift+{key}");
        if !keys.contains_key(name) && !keys.values().any(|v| chord(v) == chord(&default)) {
            keys.insert(name.into(), default);
        }
    }
}

pub fn default_keys() -> Keys {
    [
        ("visible", "KeyH"),
        ("add_toy", "ArrowUp"),
        ("remove_toy", "ArrowDown"),
        ("clear_toys", "KeyX"),
    ]
    .into_iter()
    .chain(CHALK_KEYS)
    .map(|(action, key)| (action.into(), format!("Control+Alt+Shift+{key}")))
    .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Binding {
    pub action: u32,
    pub modifiers: u32,
    pub key: u32,
}

// The panel records KeyboardEvent.code (physical location). Map to the
// native virtual key once, without installing a global keyboard monitor.
fn keycodes(code: &str) -> Option<(u32, u32)> {
    const LETTERS: [u32; 26] = [
        0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7, 16,
        6,
    ];
    const DIGITS: [u32; 10] = [29, 18, 19, 20, 21, 23, 22, 26, 28, 25];
    const FN: [u32; 12] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111];
    if let Some([b]) = code.strip_prefix("Key").map(str::as_bytes)
        && b.is_ascii_uppercase()
    {
        return Some((LETTERS[usize::from(*b - b'A')], u32::from(*b)));
    }
    if let Some([b]) = code.strip_prefix("Digit").map(str::as_bytes)
        && b.is_ascii_digit()
    {
        return Some((DIGITS[usize::from(*b - b'0')], u32::from(*b)));
    }
    if let Some(n) = code.strip_prefix('F').and_then(|v| v.parse::<usize>().ok())
        && (1..=12).contains(&n)
    {
        return Some((FN[n - 1], 0x6f + n as u32));
    }
    Some(match code {
        "Space" => (49, 0x20),
        "ArrowLeft" => (123, 0x25),
        "ArrowUp" => (126, 0x26),
        "ArrowRight" => (124, 0x27),
        "ArrowDown" => (125, 0x28),
        _ => return None,
    })
}

fn chord(value: &str) -> Option<(u32, u32)> {
    let mut parts = value.split('+');
    let code = parts.next_back()?;
    let (mac, win) = keycodes(code)?;
    let mut mask = 0u32;
    for modifier in parts {
        let bit = match modifier {
            "Alt" => 1,
            "Control" => 2,
            "Shift" => 4,
            "Meta" => 8,
            _ => return None,
        };
        if mask & bit != 0 {
            return None;
        }
        mask |= bit;
    }
    if mask & (1 | 2 | 8) == 0 {
        return None;
    }
    if cfg!(windows) && ((mask == 7 && code == "KeyQ") || code == "F12") {
        return None;
    }
    Some((mask, if cfg!(windows) { win } else { mac }))
}

/// Offer the new default once. Preserve custom bindings and never take a
/// physical chord already used by another command, even in a different order.
pub fn migrate_visibility(keys: &mut Keys) {
    let default = "Control+Alt+Shift+KeyH";
    if !keys.contains_key("visible") && !keys.values().any(|key| chord(key) == chord(default)) {
        keys.insert("visible".into(), default.into());
    }
}

pub fn game(command: u32) -> Option<&'static str> {
    match command {
        PUSH => Some("push"),
        HUNT => Some("hunt"),
        TIDY => Some("tidy"),
        _ => None,
    }
}

pub fn validate(keys: &Keys) -> Result<(), String> {
    let mut used = BTreeSet::new();
    for (cmd, value) in keys {
        if !COMMANDS.contains(&cmd.as_str()) && !cmd.starts_with("skin:") {
            return Err("未知的快捷键动作".to_owned());
        }
        let combo = chord(value)
            .ok_or("请使用 Ctrl、Alt 或系统键搭配字母、数字、方向键、空格或功能键。")?;
        if !used.insert(combo) {
            return Err("快捷键重复，请换一组按键。".into());
        }
    }
    Ok(())
}

pub fn bindings(s: &Settings, cats: &[Cat]) -> Vec<Binding> {
    let mut out = Vec::new();
    for (name, value) in &s.hotkeys {
        let id = if let Some(i) = COMMANDS.iter().position(|label| *label == name) {
            1 + i as u32
        } else if let Some(skin) = name.strip_prefix("skin:")
            && let Some(i) = cats.iter().position(|c| c.name == skin)
        {
            SKIN + i as u32
        } else {
            continue;
        };
        if let Some((modifiers, key)) = chord(value) {
            out.push(Binding {
                action: id,
                modifiers,
                key,
            });
        }
    }
    out
}

pub fn apply(s: &mut Settings, cats: &[Cat], cmd: u32) -> bool {
    match cmd {
        FOLLOW => s.follow_enabled = !s.follow_enabled,
        VISIBLE => s.pet_visible = !s.pet_visible,
        SHOW => s.pet_visible = true,
        HIDE => s.pet_visible = false,
        ROAM => s.roam_enabled = !s.roam_enabled,
        AUTOPLAY => s.toy_autoplay = !s.toy_autoplay,
        FETCH => s.toy_fetch = !s.toy_fetch,
        DRAWING => s.cursor_mode = !s.cursor_mode,
        BALL => s.cursor = if s.cursor == "yarn" { "native" } else { "yarn" }.into(),
        ACTIONS => s.actions_enabled = !s.actions_enabled,
        ADD_TOY => s.set_toy_count(if s.toys_enabled { s.toy_count + 1 } else { 1 }),
        REMOVE_TOY if s.toys_enabled => s.set_toy_count(s.toy_count.saturating_sub(1)),
        REMOVE_TOY | CLEAR_TOYS => s.set_toy_count(0),
        _ => {
            if cats.is_empty() {
                return false;
            }
            let current = cats.iter().position(|c| c.name == s.skin).unwrap_or(0);
            let index = match cmd {
                PREVIOUS => (current + cats.len() - 1) % cats.len(),
                NEXT => (current + 1) % cats.len(),
                id if id >= SKIN => (id - SKIN) as usize,
                _ => return false,
            };
            let Some(cat) = cats.get(index) else {
                return false;
            };
            s.skin.clone_from(&cat.name);
            if !s.custom_rest_schedule {
                let columbia = cat.style == crate::cat::Style::Columbia;
                s.sit_after = if columbia { 3.2 } else { 6. };
                s.nap_after = if columbia { 8. } else { 3.25 };
                s.validate_rest_times();
            }
        }
    }
    true
}

static FAILED: Mutex<Vec<u32>> = Mutex::new(Vec::new());
pub fn report(failed: Vec<u32>) {
    if let Ok(mut ids) = FAILED.lock() {
        *ids = failed;
    }
}
pub fn failures() -> Vec<u32> {
    FAILED.lock().map(|v| v.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_actions_work_independently_of_the_follow_and_visibility_flags() {
        let mut s = Settings::desktop();
        s.follow_enabled = false;
        for cmd in [HIDE, HIDE, SHOW, SHOW] {
            assert!(apply(&mut s, &[], cmd));
            assert_eq!(s.pet_visible, cmd == SHOW);
            assert!(!s.follow_enabled);
        }
        s.cursor = "native".into();
        for cmd in [ROAM, AUTOPLAY, FETCH, DRAWING, BALL, ACTIONS] {
            let saved = s.clone();
            assert!(apply(&mut s, &[], cmd) && s != saved);
            assert!(apply(&mut s, &[], cmd));
            assert_eq!(s, saved);
        }
        for name in ["push", "hunt", "tidy"] {
            let id = COMMANDS.iter().position(|k| *k == name).unwrap() as u32 + 1;
            assert_eq!(game(id), Some(name));
        }
        assert_eq!(COMMANDS[SETTINGS as usize - 1], "settings");
    }

    #[test]
    fn every_shortcut_and_all_64_avatars_fit_in_the_desktop_key_table() {
        let cats: Vec<Cat> = (0..64)
            .map(|n| Cat {
                name: format!("Cat {n}"),
                ..Cat::default()
            })
            .collect();
        let mut s = Settings::desktop();
        let names = COMMANDS
            .map(str::to_owned)
            .into_iter()
            .chain(cats.iter().map(|c| format!("skin:{}", c.name)));
        for (i, name) in names.enumerate() {
            let mods = ["Control", "Alt", "Control+Shift", "Alt+Shift"][i / 26];
            s.hotkeys.insert(
                name,
                format!("{mods}+Key{}", (b'A' + (i % 26) as u8) as char),
            );
        }
        validate(&s.hotkeys).unwrap();
        let keys = bindings(&s, &cats);
        assert_eq!(keys.len(), MAX_BINDINGS);
        assert!(keys.iter().any(|k| k.action == SKIN + 63));
    }

    #[test]
    fn old_profiles_and_desktop_commands_keep_follow_and_visibility_independent() {
        let mut s = serde_json::from_str::<Settings>(r#"{"skin":"A"}"#).unwrap();
        let cats = ["A", "B", "C"].map(|name| Cat {
            name: name.into(),
            ..Cat::default()
        });
        assert!(s.hotkeys.is_empty() && s.follow_enabled && s.pet_visible);
        assert!(apply(&mut s, &cats, FOLLOW));
        assert!(!s.follow_enabled && s.pet_visible);
        assert!(apply(&mut s, &cats, VISIBLE));
        assert!(apply(&mut s, &cats, PREVIOUS));
        assert_eq!(s.skin, "C");
        assert!(!s.follow_enabled && !s.pet_visible);
        assert!(apply(&mut s, &cats, NEXT));
        assert_eq!(s.skin, "A");
        assert!(apply(&mut s, &cats, SKIN + 1));
        assert_eq!(s.skin, "B");
        assert!(!apply(&mut s, &cats, SKIN + 50));
        apply(&mut s, &cats, VISIBLE);
        assert!(!s.follow_enabled && s.pet_visible);
        apply(&mut s, &cats, FOLLOW);
        assert!(s.follow_enabled);
    }

    #[test]
    fn toy_keys_handle_an_empty_desk_the_limit_and_the_last_ball() {
        let mut s = Settings::desktop();
        let original = s.clone();
        validate(&s.hotkeys).unwrap();
        let ids = bindings(&s, &[])
            .into_iter()
            .map(|b| b.action)
            .collect::<BTreeSet<_>>();
        assert_eq!(
            ids,
            BTreeSet::from([
                VISIBLE,
                ADD_TOY,
                REMOVE_TOY,
                CLEAR_TOYS,
                CHALK,
                UNDO_CHALK,
                CLEAR_CHALK
            ])
        );
        assert!(apply(&mut s, &[], REMOVE_TOY));
        assert!(!s.toys_enabled);
        for i in 1..=26 {
            assert!(apply(&mut s, &[], ADD_TOY));
            assert!(s.toys_enabled && s.toy_count == i.min(24));
        }
        assert!(apply(&mut s, &[], REMOVE_TOY));
        assert_eq!(s.toy_count, 23);
        assert!(apply(&mut s, &[], CLEAR_TOYS));
        assert!(!s.toys_enabled);
        apply(&mut s, &[], ADD_TOY);
        assert_eq!(s.toy_count, 1);
        apply(&mut s, &[], REMOVE_TOY);
        assert!(!s.toys_enabled);
        s.toy_count = original.toy_count;
        assert_eq!(s, original);
    }

    #[test]
    fn shortcut_duplicates_and_unmodified_typing_are_rejected() {
        let mut s = Settings::default();
        s.hotkeys
            .insert("follow".into(), "Control+Alt+Shift+KeyF".into());
        s.hotkeys
            .insert("next".into(), "Alt+Control+Shift+KeyF".into());
        assert!(validate(&s.hotkeys).is_err());
        for key in ["Shift+KeyA", "Digit1", "KeyQ", "Alt+Alt+KeyB", "Meta+F99"] {
            assert!(chord(key).is_none(), "{key}");
        }
        s.hotkeys
            .insert("next".into(), "Control+Alt+ArrowRight".into());
        s.hotkeys.insert("skin:B".into(), "Alt+Digit1".into());
        assert!(validate(&s.hotkeys).is_ok());
        let mut cats = ["A", "B"].map(|name| Cat {
            name: name.into(),
            ..Cat::default()
        });
        let saved = serde_json::to_vec(&s).unwrap();
        let s: Settings = serde_json::from_slice(&saved).unwrap();
        assert_eq!(bindings(&s, &cats)[2].action, SKIN + 1);
        cats.reverse();
        assert_eq!(bindings(&s, &cats)[2].action, SKIN);
        assert_eq!(bindings(&s, &cats)[0].modifiers, 7);
        assert_eq!(bindings(&s, &cats[..0]).len(), 2);
    }
}
