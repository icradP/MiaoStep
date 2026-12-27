// SPDX-License-Identifier: AGPL-3.0-only
//! Deterministic desktop-motion preview. No HWND, input hooks or system cursors.
use super::{Placement, Pointer, Screen, glyph};
use crate::{Scene, cat, preview::composite, raster::smooth};
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::Path,
};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    UI::WindowsAndMessaging::{
        OCR_APPSTARTING, OCR_IBEAM, OCR_NO, OCR_NORMAL, OCR_SIZEALL, OCR_SIZENESW, OCR_SIZENS,
        OCR_SIZENWSE, OCR_SIZEWE, OCR_WAIT,
    },
};

const W: usize = 768;
const H: usize = 366;
const N: usize = 320;
const MARK: usize = 64;
const FPS: usize = 60;
const DT: f32 = 1. / FPS as f32;
const CLIPS: [(usize, usize, &str); 67] = [
    (0, 156, "慢走与小步后退"),
    (0, 144, "连续转向"),
    (0, 165, "快跑、停步与挪位"),
    (1, 150, "单击与连续拍爪"),
    (1, 120, "双键长按与松开"),
    (1, 135, "按住拖动"),
    (1, 135, "拖选文字与越界避让"),
    (2, 186, "滚轮换向与停稳"),
    (2, 210, "四角避让"),
    (0, 96, "等待与恢复"),
    (1, 105, "音量气泡"),
    (2, 228, "睡眠与轻推唤醒"),
    (0, 330, "短暂唤醒后再睡"),
    (1, 540, "指针切换"),
    (0, 240, "自定义事件气泡"),
    (0, 300, "顶边抬爪与收手"),
    (0, 180, "移动并滚动唤醒"),
    (0, 420, "悬停让位与伸爪"),
    (0, 180, "快速反向拖放"),
    (2, 300, "急停与短距离后退"),
    (2, 240, "滚轮方向气泡"),
    (0, 300, "文字指针与等待"),
    (0, 540, "边角气泡与休息"),
    (0, 360, "连点与长按"),
    (0, 840, "短醒后的四向拍爪"),
    (0, 300, "上沿睡眠与飘字"),
    (1, 150, "忙碌指针的衔接"),
    (2, 330, "斜向慢移与转身"),
    (0, 540, "洗脸和打盹气泡"),
    (1, 240, "后退与重新起步"),
    (0, 240, "快速折返与停步"),
    (2, 240, "划词中途停顿"),
    (1, 360, "熟睡时向右轻推"),
    (2, 360, "熟睡时向右轻推"),
    (0, 360, "顶边让位与拖动"),
    (0, 360, "短醒后向下移动与回身"),
    (0, 360, "离开顶边时的收爪"),
    (1, 360, "反向拖动后慢慢续拖"),
    (2, 360, "睡梦中跟随指针变化"),
    (0, 360, "慢走加速与短退"),
    (2, 360, "斜向慢走与直角转弯"),
    (1, 360, "停稳后轻推与再起步"),
    (2, 360, "慢速斜退与持续转向"),
    (0, 360, "侧身滚动与换向"),
    (1, 360, "忙碌结束与双爪提示"),
    (2, 360, "贴边停步与下角转身"),
    (0, 360, "划词松手与重新进入"),
    (1, 360, "轻推、挪位与再次移动"),
    (2, 360, "直角转弯后极慢横移"),
    (0, 360, "伸爪时眨眼和动耳"),
    (0, 360, "短醒后落地与收步"),
    (2, 360, "斜向缓行与转弯"),
    (0, 360, "斜向落到右侧边缘"),
    (1, 360, "轻推后很快睡回去"),
    (0, 360, "沿右侧边缘下落"),
    (0, 360, "向上急移后伸爪"),
    (1, 360, "翻滚中长按和连点"),
    (0, 360, "长距离靠边后拍爪"),
    (2, 360, "回正时接上斜退"),
    (1, 360, "滚动中的连击气泡"),
    (0, 360, "从睡眠斜移到左上角"),
    (0, 360, "贴顶横移到右上角"),
    (1, 360, "调音量后切换到等待"),
    (0, 360, "顶边松爪与再次入睡"),
    (2, 360, "极慢斜退与回正"),
    (1, 360, "滚动后立即按下"),
    (0, 360, "按住后进入文字区"),
];

struct Input {
    pt: POINT,
    buttons: u8,
    wheel: i32,
    volume: i32,
    role: u32,
    note: &'static str,
}

fn sample(clip: usize, tick: usize) -> Input {
    let t = tick as f32;
    let ramp = |a: usize, b: usize| smooth((t - a as f32) / (b - a) as f32);
    let mut i = Input {
        pt: POINT { x: 384, y: 240 },
        buttons: 0,
        wheel: 0,
        volume: 0,
        role: OCR_NORMAL,
        note: "",
    };
    match clip {
        0 => {
            i.pt.x = (249. + 214. * ramp(5, 93) - 16. * ramp(95, 119) + 39. * ramp(123, 153))
                .round() as i32;
            if (95..123).contains(&tick) {
                i.note = "短距离反向";
            }
        }
        1 => {
            let a = 5.9 * t / 143.;
            i.pt.x = (384. + 110. * a.sin()).round() as i32;
            i.pt.y = (251. - 43. * a.cos()).round() as i32;
        }
        2 => {
            i.pt.x = (150. + 474. * ramp(5, 56)).round() as i32;
            i.pt.y -= (30. * ramp(5, 56)).round() as i32;
            if tick >= 56 {
                i.note = "鼠标已停";
            }
        }
        3 => {
            i.buttons = match tick {
                10..=13 | 84..=87 | 96..=99 | 108..=111 => 1,
                45..=48 => 2,
                _ => 0,
            };
            i.note = match tick {
                10..=36 => "左键",
                45..=71 => "右键",
                84..=135 => "左键三连击",
                _ => "",
            };
        }
        4 => {
            if (10..86).contains(&tick) {
                i.buttons = 3;
                i.note = "左右键按住";
            } else if tick >= 86 {
                i.note = "松开";
            }
        }
        5 => {
            i.pt.x = (192. + 369. * ramp(20, 100)).round() as i32;
            i.pt.y = (288. - 50. * (std::f32::consts::PI * ramp(20, 100)).sin()).round() as i32;
            if (8..107).contains(&tick) {
                i.buttons = 1;
                if tick >= 28 {
                    i.role = OCR_SIZEALL;
                }
            }
        }
        6 => {
            i.pt.x = (182. + 452. * ramp(20, 101)).round() as i32;
            i.pt.y = 282;
            if i.pt.x < 586 {
                i.role = OCR_IBEAM;
            }
            if (10..112).contains(&tick) {
                i.buttons = 1;
            }
        }
        7 => {
            if (6..130).contains(&tick) {
                let down = tick < 66;
                i.note = if down { "向下滚动" } else { "向上滚动" };
                if tick % 4 == 2 {
                    i.wheel = if down { -120 } else { 120 };
                }
            }
        }
        8 => {
            let corners = [
                (384, 220),
                (12, 12),
                (755, 12),
                (755, 353),
                (12, 353),
                (384, 220),
            ];
            let j = (tick / 42).min(4);
            let u = ramp(j * 42, j * 42 + 27);
            let (x, y) = corners[j];
            let (a, b) = corners[j + 1];
            i.pt.x = x + ((a - x) as f32 * u).round() as i32;
            i.pt.y = y + ((b - y) as f32 * u).round() as i32;
        }
        9 if (6..67).contains(&tick) => i.role = OCR_WAIT,
        10 if (12..53).contains(&tick) => {
            i.volume = i32::from(tick == 12);
            i.note = "调高音量";
        }
        11 => {
            i.pt.x += (6. * ramp(43, 49)).round() as i32;
            i.note = match tick {
                0..43 => "已跳过静置等待",
                43..88 => "轻移 6 像素",
                _ => "",
            };
        }
        12 => {
            // Replay the observed relative movement and one ordinary click.
            let moved = tick >= 36;
            i.pt.x = if moved { 504 } else { 265 };
            i.pt.y = if moved { 231 } else { 260 };
            i.buttons = u8::from(tick == 36);
            i.note = match tick {
                0..36 => "睡眠中",
                36..94 => "右移后单击",
                94..153 => "侧身让位",
                153..210 => "坐下",
                210..276 => "趴下",
                _ => "继续睡觉",
            };
        }
        13 => {
            let slot = tick / 45;
            i.role = super::ROLES[slot];
            i.note = [
                "普通",
                "文字",
                "链接",
                "等待",
                "后台忙碌",
                "十字",
                "禁止",
                "移动",
                "左右缩放",
                "上下缩放",
                "左上右下",
                "右上左下",
            ][slot];
        }
        14 => {
            i.pt.y = 286;
            if tick < 96 {
                i.note = "单击";
                i.buttons = u8::from(tick == 10);
            } else if tick < 204 {
                i.note = "忙碌";
                i.role = OCR_WAIT;
            }
        }
        15 => {
            i.pt.x = (297. + 144. * ramp(122, 178)).round() as i32;
            i.pt.y = (231. - 219. * ramp(8, 70) + 219. * ramp(223, 285)).round() as i32;
            i.note = match tick {
                8..70 => "靠近顶边",
                70..122 => "抬起前爪",
                122..178 => "沿顶边移动",
                223..285 => "离开顶边",
                _ => "",
            };
        }
        16 => {
            i.pt.y = 191;
            if tick == 42 {
                i.wheel = -120;
            }
            i.note = match tick {
                0..42 => "镜头跟随指针",
                42..96 => "上移并下滚一格",
                _ => "恢复站姿",
            };
        }
        17 => {
            i.pt.y = 239;
            (i.role, i.note) = match tick {
                0..44 => (OCR_NORMAL, "睡眠中"),
                44..97 => (OCR_IBEAM, "给文字让位"),
                97..151 => (OCR_NO, "禁止操作"),
                151..210 => (OCR_SIZENS, "面向下方"),
                210..265 => (OCR_SIZENESW, "向左下伸爪"),
                265..325 => (OCR_SIZEWE, "横向伸爪"),
                325..384 => (OCR_SIZENWSE, "向右下伸爪"),
                _ => (OCR_NORMAL, "收爪"),
            };
        }
        18 => {
            // Approach from the right, then drag back across the previous
            // stroke. The same press and release offsets go to the desktop.
            i.pt = match tick {
                0..38 => POINT { x: 672, y: 218 },
                38..40 => POINT { x: 114, y: 273 },
                _ => POINT { x: 477, y: 278 },
            };
            i.buttons = u8::from((38..42).contains(&tick));
            i.note = match tick {
                0..38 => "从右侧靠近",
                38..42 => "按住拖动",
                42..54 => "松开并让位",
                _ => "收步",
            };
        }
        19 => {
            // At 192 DPI, 50 px in one 60 Hz frame is 1500 logical px/s.
            let across = tick.saturating_sub(30).min(9) as i32;
            let back = tick.saturating_sub(60).min(17) as i32;
            let return_run = tick.saturating_sub(146).min(6) as i32;
            i.pt.x = 152 + 50 * across - 2 * back - 70 * return_run;
            i.pt.y = 231;
            i.note = match tick {
                30..40 => "向右甩动",
                40..61 | 153..185 => "急停",
                61..87 => "短距离反向",
                146..153 => "快速转身",
                _ => "原地停留",
            };
        }
        20 => {
            i.pt.y = 275;
            if (14..146).contains(&tick) && tick % 6 == 2 {
                i.wheel = if tick < 80 { 120 } else { -120 };
            }
            i.note = match tick {
                14..80 => "向上滚动",
                80..146 => "反向下滚",
                146..210 => "停止滚动",
                _ => "",
            };
        }
        21 => {
            i.pt.y = 311;
            (i.role, i.note) = match tick {
                0..65 => (OCR_IBEAM, "进入文本区"),
                65..190 => (OCR_WAIT, "系统忙碌"),
                _ => (OCR_NORMAL, "恢复"),
            };
        }
        22 => {
            let q = ramp(119, 164);
            i.pt.x = (14. + 365. * q).round() as i32;
            i.pt.y = (14. + 229. * q).round() as i32;
            i.buttons = u8::from((41..46).contains(&tick));
            i.note = match tick {
                0..41 => "左上角",
                41..119 => "点击时保持站位",
                119..165 => "离开边缘",
                _ => "缩短休息时间演示",
            };
        }
        23 => {
            i.pt.y = 294;
            i.buttons = u8::from(
                (16..96).contains(&tick) && (tick - 16) % 16 < 3 || (164..284).contains(&tick),
            );
            i.note = match tick {
                16..32 => "单击",
                32..48 => "双击",
                48..96 => "连续拍爪",
                164..194 => "前爪按住",
                194..284 => "保持长按",
                284..330 => "松手收爪",
                _ => "",
            };
        }
        24 => {
            i.pt.y = 209;
            i.buttons = u8::from(matches!(tick, 30 | 212 | 372 | 532));
            i.note = match tick {
                0..30 => "镜头跟随指针",
                30..212 => "上移后轻点",
                212..372 => "下移后轻点",
                372..532 => "右扑与挪位",
                532..682 => "左扑与挪位",
                _ => "回到睡眠",
            };
        }
        25 => {
            i.pt.y = 36;
            if tick >= 144 {
                i.role = OCR_IBEAM;
                i.note = "文字光标旁留出空隙";
            } else {
                i.note = "沿屏幕上边缘睡觉";
            }
        }
        26 => {
            if (12..132).contains(&tick) {
                i.role = if tick < 63 { OCR_WAIT } else { OCR_APPSTARTING };
                i.note = if tick < 63 { "等待" } else { "后台启动" };
            }
        }
        27 => {
            // Integer pointer samples at 60 logical px/s, 150 degrees
            // clockwise on the X / downward Y plane, then an actual stop.
            let d = (t - 36.).clamp(0., 79.);
            i.pt.x = 326 + 2 * (0.5 * d).round() as i32;
            i.pt.y = 330 - 2 * (0.8660254 * d).round() as i32;
            i.note = match tick {
                0..36 => "",
                36..115 => "向右上慢移",
                115..168 => "停步",
                _ => "侧身回正",
            };
        }
        28 => {
            i.pt.y = 278;
            i.note = "缩短休息时间演示";
        }
        29 => {
            let distance =
                (t - 12.).clamp(0., 90.) - (t - 102.).clamp(0., 15.) + (t - 117.).clamp(0., 60.);
            i.pt.x = 224 + 2 * distance as i32;
            i.pt.y = 255;
            i.note = match tick {
                12..102 => "慢走",
                102..117 => "后退十五像素",
                117..177 => "重新向前",
                _ => "",
            };
        }
        30 => {
            i.pt.x = 180 + 12 * ((tick as i32 - 24).clamp(0, 32) - (tick as i32 - 56).clamp(0, 20));
            i.pt.y = 245;
            i.note = match tick {
                24..56 => "向右快跑",
                56..76 => "向左折返",
                76..111 => "急停",
                111..184 => "主动挪位",
                _ => "",
            };
        }
        31 => {
            i.pt.x = (158. + 183. * ramp(24, 65) + 165. * ramp(139, 175)).round() as i32;
            i.pt.y = 282;
            i.role = OCR_IBEAM;
            i.buttons = u8::from((18..181).contains(&tick));
            i.note = match tick {
                24..65 => "按住划词",
                65..139 => "保持按住",
                139..181 => "继续划词",
                181..225 => "松开",
                _ => "",
            };
        }
        32 | 33 => {
            // Identical 8 logical-pixel nudges at 192 DPI. Hold the camera
            // still so both the hotspot and the returning chin are visible.
            i.pt.x = if tick < 60 { 344 } else { 360 };
            i.pt.y = 254;
            i.note = match tick {
                0..60 => "观察定位环",
                60..100 => "右移八像素",
                100..300 => "保持静止",
                _ => "再次入睡",
            };
        }
        34 => {
            // At a fixed 52 logical pixels from the top, first make a
            // text field appear under the pointer, then start a plain drag.
            i.pt.y = 104;
            i.pt.x = (300. + 186. * ramp(116, 163) - 216. * ramp(280, 324)).round() as i32;
            if (56..194).contains(&tick) {
                i.role = OCR_IBEAM;
            }
            i.buttons = u8::from((112..168).contains(&tick) || (232..330).contains(&tick));
            i.note = match tick {
                0..56 => "停在上沿附近",
                56..112 => "原地切入文字",
                112..168 => "向右划词",
                168..232 => "松开并恢复",
                232..280 => "原地长按",
                280..330 => "向左拖动",
                _ => "松手",
            };
        }
        35 => {
            // Keep the camera centred on the pointer. A sleeping cat
            // follows a large downward stroke, then a short press.
            i.pt.y = 234;
            i.buttons = u8::from(tick == 50);
            i.note = match tick {
                0..48 => "熟睡",
                48..81 => "向下移动并单击",
                81..165 => "收步后回身",
                165..290 => "坐下再趴下",
                _ => "再次入睡",
            };
        }
        36 => {
            // Approach in short stages. At 192 DPI the marker moves
            // between 5, 26, 51 and 80 logical pixels from the top.
            i.pt.y = (10. + 42. * ramp(60, 84) + 50. * ramp(148, 172) + 58. * ramp(236, 260))
                .round() as i32;
            i.note = match tick {
                0..60 => "在顶部伸爪",
                60..148 => "下移一小段",
                148..236 => "贴近定位环",
                _ => "收爪并站稳",
            };
        }
        37 => {
            // A fast reversal, a brief pause, then a much slower drag.
            // Small increments should release the turn before button up.
            i.pt = match tick {
                0..48 => POINT { x: 656, y: 230 },
                48..50 => POINT { x: 116, y: 278 },
                _ => POINT {
                    x: 472 + (t - 68.).clamp(0., 144.) as i32,
                    y: 278,
                },
            };
            i.buttons = u8::from((48..224).contains(&tick));
            i.note = match tick {
                0..48 => "从右侧靠近",
                48..68 => "反向拖动",
                68..212 => "每帧向右一像素",
                212..224 => "按住停顿",
                _ => "松手收步",
            };
        }
        38 => {
            i.pt.y = 250;
            (i.role, i.note) = match tick {
                0..48 => (OCR_NORMAL, "保持静止"),
                48..126 => (OCR_IBEAM, "给文字光标让位"),
                126..198 => (OCR_NORMAL, "稍停再落下"),
                198..276 => (OCR_NO, "禁止操作"),
                _ => (OCR_NORMAL, "继续安睡"),
            };
        }
        39 => {
            let travel = (tick as i32 - 18).clamp(0, 108) + 30 * (tick as i32 - 126).clamp(0, 10)
                - (tick as i32 - 152).clamp(0, 26)
                + (tick as i32 - 178).clamp(0, 64);
            i.pt = POINT {
                x: 158 + travel,
                y: 250,
            };
            i.note = match tick {
                0..127 => "慢走",
                127..152 => "加速后急停",
                152..178 => "退十三像素",
                178..243 => "恢复前行",
                _ => "停稳",
            };
        }
        40 => {
            let up = (t - 12.).clamp(0., 120.);
            let down = (t - 132.).clamp(0., 120.);
            i.pt = POINT {
                x: (290. + 0.8 * up + 0.6 * down).round() as i32,
                y: (306. - 0.6 * up + 0.8 * down).round() as i32,
            };
            i.note = match tick {
                0..132 => "沿斜线移动",
                132..253 => "顺时针转九十度",
                _ => "停步",
            };
        }
        41 => {
            let right = 2 * (tick as i32 - 12).clamp(0, 72);
            let nudge = 2 * (tick as i32 - 168).clamp(0, 3);
            let down = (tick as i32 - 193).clamp(0, 78);
            i.pt = POINT {
                x: 270 + right,
                y: 210 + nudge + down,
            };
            i.note = match tick {
                0..85 => "向右走",
                85..169 => "停稳让位",
                169..194 => "向下轻推三像素",
                194..272 => "继续下移",
                _ => "收步",
            };
        }
        42 => {
            // A slow 115-degree bend sampled on a physical pixel grid.
            let a = 263_f32.to_radians();
            let b = (-212_f32).to_radians();
            let travel = 4. * t.min(60.);
            let back = (t - 60.).clamp(0., 216.) * (2. / 3.);
            i.pt = POINT {
                x: 578 + (a.sin() * travel + b.sin() * back + 0.90).round() as i32,
                y: 316 + (a.cos() * travel + b.cos() * back + 0.99).round() as i32,
            };
            i.note = match tick {
                0..61 => "向左上移动",
                61..103 => "缓慢向斜后方退",
                103..277 => "沿新方向继续走",
                _ => "停下让位",
            };
        }
        43 => {
            i.pt = POINT {
                x: 305 + (t.clamp(0., 36.) * 3.).round() as i32,
                y: 248,
            };
            i.wheel = match tick {
                90 => 120,
                200 | 204 | 208 | 212 | 216 | 220 => -120,
                _ => 0,
            };
            i.note = match tick {
                0..90 => "走到指针旁",
                90..159 => "向上滚一格",
                159..200 => "稍停",
                200..266 => "向下连续滚动",
                _ => "落地收步",
            };
        }
        44 => {
            let drive = (tick as i32 - 80).clamp(0, 42);
            i.pt = POINT {
                x: 260 + 5 * drive,
                y: 290,
            };
            if (25..80).contains(&tick) {
                i.role = OCR_WAIT;
            }
            i.buttons = match tick {
                174..177 | 182..184 | 215..219 => 1,
                184..194 => 3,
                _ => 0,
            };
            i.note = match tick {
                0..25 => "准备",
                25..80 => "等待应用响应",
                80..123 => "忙碌结束后移动",
                123..174 => "停稳",
                174..184 => "连续轻点",
                184..215 => "左右键合拍",
                _ => "松开后再次单击",
            };
        }
        45 => {
            i.pt = POINT {
                x: (310. - 306. * ramp(10, 75) + 236. * ramp(273, 330)).round() as i32,
                y: (194. + 168. * ramp(150, 196) - 98. * ramp(273, 330)).round() as i32,
            };
            i.note = match tick {
                0..75 => "向左靠边",
                75..150 => "沿左边停住",
                150..196 => "沿边向下走",
                196..273 => "在左下角停住",
                _ => "回到屏幕内",
            };
        }
        46 => {
            i.pt.x = (158. + 323. * ramp(51, 123) + 151. * ramp(212, 242) - 182. * ramp(262, 300))
                .round() as i32;
            i.pt.y = 282;
            if i.pt.x < 586 {
                i.role = OCR_IBEAM;
            }
            i.buttons = u8::from((46..130).contains(&tick));
            i.note = match tick {
                0..46 => "进入输入框",
                46..130 => "按住并划词",
                130..212 => "松手后留在原框内",
                212..262 => "移到框外",
                _ => "重新进入输入框",
            };
        }
        47 => {
            i.pt = POINT {
                x: (233. + 158. * ramp(10, 74) + 140. * ramp(143, 193) - 168. * ramp(247, 305))
                    .round() as i32,
                y: 284 + 2 * i32::from(tick >= 99),
            };
            i.note = match tick {
                0..75 => "向右慢走",
                75..99 => "停步后开始回正",
                99..143 => "向下轻推一像素",
                143..194 => "继续向右走",
                194..247 => "停步后挪位",
                _ => "反向起步",
            };
        }
        48 => {
            // Show the original integer positions at double size. The
            // camera follows the first part of the vertical stroke.
            i.pt = POINT {
                x: 357 + 2 * ((t - 60.).max(0.) * 4. / FPS as f32).round() as i32,
                y: 205 + (t.min(60.) * 1.2).round() as i32,
            };
            i.note = if tick <= 60 {
                "向下移动"
            } else {
                "转向右侧每秒四像素"
            };
        }
        49 => {
            i.pt.y = 249;
            i.role = if tick < 242 { OCR_SIZENS } else { OCR_NORMAL };
            i.note = match tick {
                0..140 => "停在窗口边界",
                140..167 => "自然眨眼",
                167..242 => "保持伸爪并轻动耳朵",
                _ => "收回前爪",
            };
        }
        50 => {
            i.pt.y = 288;
            i.note = match tick {
                0..76 => "熟睡",
                76..102 => "快速下移后落地",
                102..218 => "收步并侧身",
                _ => "重新入睡",
            };
        }
        51 => {
            let (x, y) = slow_corner(tick);
            i.pt = POINT {
                x: 388 + x,
                y: 305 + y / 2,
            };
            i.note = if tick <= 60 {
                "向左上移动"
            } else {
                "转向右侧，缓慢斜走"
            };
        }
        52 => {
            // The guide marks the right edge of the simulated monitor.
            i.pt = POINT {
                x: if tick < 60 { 372 } else { 671 },
                y: if tick < 60 { 210 } else { 272 },
            };
            i.note = match tick {
                0..60 => "熟睡",
                60..80 => "斜向右下方落地",
                80..160 => "收起尾巴，侧身站稳",
                _ => "留在边缘休息",
            };
        }
        53 => {
            i.pt = POINT {
                x: 365 + 12 * i32::from(tick >= 80),
                y: 268,
            };
            i.note = match tick {
                0..80 => "熟睡",
                80..146 => "轻推六像素",
                146..234 => "醒来伸腰",
                _ => "蜷起身睡回去",
            };
        }
        54 => {
            i.pt = POINT {
                x: 673,
                y: if tick < 60 { 215 } else { 280 },
            };
            i.note = match tick {
                0..60 => "停在屏幕右边",
                60..82 => "沿右边快速向下",
                82..145 => "迈出最后一步",
                _ => "侧身停稳",
            };
        }
        55 => {
            // Keep world coordinates for both placement and physics.
            i.pt = if tick < 60 {
                POINT { x: 748, y: 1284 }
            } else {
                POINT { x: 384, y: 52 }
            };
            i.note = match tick {
                0..60 => "熟睡",
                60..76 => "快速移向顶边",
                76..145 => "向上伸爪",
                _ => "留在顶边",
            };
        }
        56 => {
            i.pt.y = 269;
            i.wheel = match tick {
                40 => 120,
                180 => -120,
                _ => 0,
            };
            i.buttons = match tick {
                41..106 | 181 | 199 => 1,
                187 => 2,
                193 => 4,
                _ => 0,
            };
            i.note = match tick {
                0..40 => "准备滚动",
                40..106 => "滚动一格后按住左键",
                106..180 => "松开左键",
                180..210 => "反向滚动后连点左、右、中、左",
                _ => "落地后依次拍爪",
            };
        }
        57 => {
            i.pt = POINT {
                x: if tick < 60 { 1494 } else { 72 },
                y: 240,
            };
            i.buttons = u8::from((62..64).contains(&tick));
            i.note = match tick {
                0..60 => "停在右侧",
                60..62 => "快速向左移动",
                62..87 => "已点击，观察前爪",
                87..138 => "落地后收爪",
                _ => "靠边站稳",
            };
        }
        58 => {
            i.pt = retreat_sample((tick + 1) * 144 / FPS);
            i.note = match tick {
                0..60 => "斜向右上移动",
                60..87 => "停顿约 0.45 秒",
                87..220 => "每秒 8 像素斜退",
                _ => "逐渐转身",
            };
        }
        59 => {
            i.pt.y = 269;
            i.wheel = match tick {
                42 => 120,
                200 => -120,
                _ => 0,
            };
            i.buttons = u8::from(matches!(tick, 46 | 56 | 66 | 204 | 214 | 224));
            i.note = match tick {
                0..42 => "准备滚动",
                42..105 => "上滚后连点三次",
                105..200 => "松开，等猫咪停稳",
                200..261 => "下滚后连点三次",
                _ => "等气泡收起",
            };
        }
        60 | 61 => {
            let across = clip == 61;
            i.pt = if !across && tick < 60 {
                POINT { x: 778, y: 760 }
            } else {
                POINT {
                    x: if across && tick >= 60 { 1496 } else { 70 },
                    y: 26,
                }
            };
            i.note = match tick {
                0..60 => "熟睡中",
                60..64 => "指针到达顶角",
                64..82 if across => "身体向上摆动",
                64..82 => "伸爪靠近定位环",
                82..218 => "在顶边停留",
                _ => "收爪休息",
            };
        }
        62 => {
            i.pt.y = 278;
            i.volume = match tick {
                36 | 213 => 1,
                81 => -1,
                _ => 0,
            };
            if (81..162).contains(&tick) || (238..334).contains(&tick) {
                i.role = OCR_WAIT;
            }
            i.note = match tick {
                0..36 => "准备调节音量",
                36..81 => "调高音量",
                81..162 => "调低音量，进入等待",
                162..213 => "恢复",
                213..238 => "再次调高音量",
                238..334 => "进入等待",
                _ => "恢复",
            };
        }
        63 => {
            i.pt = POINT {
                x: 384,
                y: if tick < 30 { 1300 } else { 30 },
            };
            i.note = match tick {
                0..30 => "熟睡中",
                30..182 => "靠近顶边，抓住引导线",
                182..237 => "收爪，松开引导线",
                237..270 => "蜷身准备睡觉",
                _ => "重新睡着",
            };
        }
        64 => {
            i.pt = slow_retreat((tick + 1) * 75 / FPS);
            i.note = match tick {
                0..60 => "向左上移动",
                60..86 => "短暂停顿",
                86..290 => "每秒 4 像素斜退",
                _ => "继续向后移动",
            };
        }
        66 => {
            // A press just outside an editor can be sampled before the
            // stock arrow changes into the I-beam. Keep the down point.
            i.pt.x = 359
                + i32::from(tick >= 42)
                + (112. * ramp(104, 147) - 142. * ramp(178, 212)).round() as i32;
            i.pt.y = 238;
            i.buttons = u8::from((42..244).contains(&tick));
            if i.pt.x >= 360 {
                i.role = OCR_IBEAM;
            }
            i.note = match tick {
                0..42 => "靠近文字区",
                42..104 => "按下后移入一像素",
                104..178 => "继续拖动",
                178..244 => "移出文字区",
                _ => "松开恢复",
            };
        }
        65 => {
            i.pt.y = 259;
            i.buttons = u8::from((42..158).contains(&tick) || (218..222).contains(&tick));
            i.wheel = match tick {
                42 => 120,
                218 => -120,
                _ => 0,
            };
            i.note = match tick {
                0..42 => "准备滚动",
                42..68 => "上滚后立即按下",
                68..158 => "继续按住",
                158..218 => "松开",
                218..245 => "下滚后立即点按",
                _ => "落地拍爪",
            };
        }
        _ => {}
    }
    i
}

// The input uses one fixed screen direction recorded from the initial
// stance. Never derive the second leg from the result under comparison.
fn slow_retreat(sample: usize) -> POINT {
    let origin = POINT { x: 485, y: 272 };
    if sample == 0 {
        return origin;
    }
    let first = 226_f32.to_radians();
    let second = -0.184_381_49_f32;
    let step = 93. * (1. / 75.) * sample.min(75) as f32;
    let rear = (4 * sample.saturating_sub(108)) as f32 * (1. / 75.);
    POINT {
        x: origin.x + ((first.sin() * step + second.sin() * rear) * 1.75 + 0.81).round() as i32,
        y: origin.y + ((first.cos() * step + second.cos() * rear) * 1.75 + 0.54).round() as i32,
    }
}

// Replay the same integer mouse packets for both engines at 144 Hz,
// independent of the video sampling rate. The second bearing was taken
// once from the approach, so a different turn cannot change the input.
fn retreat_sample(sample: usize) -> POINT {
    if sample == 0 {
        return POINT { x: 290, y: 264 };
    }
    let step = sample.min(144) as f32 / 144. * 120.;
    let after = sample.saturating_sub(144 + 64) as f32 * 8. / 144.;
    let a = 118_f32.to_radians();
    let b = -0.015_73_f32;
    POINT {
        x: 290 + ((step * a.sin() + after * b.sin()) * 1.75 + 0.99).round() as i32,
        y: 264 + ((step * a.cos() + after * b.cos()) * 1.75 + 0.82).round() as i32,
    }
}

// A 96 DPI mouse path shown at double size. The outgoing stroke is
// perpendicular to the cat's screen bearing at the end of the first second.
fn slow_corner(tick: usize) -> (i32, i32) {
    let a = 190_f32.to_radians();
    let d = tick.min(FPS) as f32 / FPS as f32 * 93.;
    let s = tick.saturating_sub(FPS) as f32 / FPS as f32 * 4.;
    (
        2 * (a.sin() * d + 0.983_068_47 * s).round() as i32,
        2 * (a.cos() * d - 0.183_238_69 * s).round() as i32,
    )
}

fn blit(frame: &mut [[u8; 3]], pixels: &[u32], n: usize, x: i32, y: i32) {
    for (row, src) in pixels.chunks_exact(n).enumerate() {
        let py = y + row as i32;
        if !(0..H as i32).contains(&py) {
            continue;
        }
        for (col, &v) in src.iter().enumerate() {
            let px = x + col as i32;
            if v >> 24 != 0 && (0..W as i32).contains(&px) {
                let dst = &mut frame[py as usize * W + px as usize];
                *dst = composite(v, u32::from_be_bytes([0, dst[0], dst[1], dst[2]]));
            }
        }
    }
}

pub(super) fn write(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let file = File::create(dir.join("replay.rgb")).map_err(|e| e.to_string())?;
    let mut out = BufWriter::new(file);
    let mut frames = vec![[0u8; 3]; W * H];
    let mut clips = vec![];
    let mut notes = Vec::<(usize, usize, &str)>::new();
    let mut index = 0;
    let glyphs = super::ROLES.map(|id| (id, glyph::pixels(MARK, id, "ring")));
    let skins = [
        include_str!("../../cats/01-Black.json"),
        include_str!("../../cats/02-Columbia.json"),
        include_str!("../../cats/03-Sesame.json"),
    ];
    for (clip, (skin, count, title)) in CLIPS.into_iter().enumerate() {
        let mut scene = Scene::new();
        scene.cats = vec![cat::parse(skins[skin])?];
        if clip == 14 {
            scene.motion.settings.say_click = "收到啦！".into();
            scene.motion.settings.say_wait = "等一下喵".into();
        }
        if clip == 20 {
            let cfg = &mut scene.motion.settings;
            cfg.say_scroll_up = "往上翻".into();
            cfg.say_scroll_down = "往下翻".into();
            cfg.say_scroll_end = "停好啦".into();
        }
        if clip == 21 {
            let cfg = &mut scene.motion.settings;
            cfg.say_text = "我来给你让个位置".into();
            cfg.say_wait = "等一等".into();
            cfg.say_wait_end = "好了喵！".into();
        }
        if clip == 22 {
            let cfg = &mut scene.motion.settings;
            cfg.say_left = "我在这里等着你喵".into();
            cfg.sit_after = 1.4;
            cfg.groom_delay = 0.55;
            cfg.stretch = false;
            cfg.lie_after = 3.8;
            cfg.sleep_after = 4.6;
        }
        if clip == 23 {
            let cfg = &mut scene.motion.settings;
            cfg.say_left = "拍一下".into();
            cfg.say_combo = "再一下".into();
            cfg.say_multi = "接住啦！".into();
            cfg.say_hold = "抓牢了".into();
        }
        if clip == 28 {
            let cfg = &mut scene.motion.settings;
            cfg.sit_after = 1.2;
            cfg.groom_delay = 0.85;
            cfg.stretch = false;
            cfg.lie_after = 4.15;
            cfg.doze_delay = 0.8;
            cfg.sleep_after = 6.6;
            cfg.say_groom = "洗洗脸".into();
            cfg.say_doze = "有点困啦".into();
        }
        if clip == 31 {
            scene.motion.settings.say_select_pause = "读到这里".into();
            scene.motion.settings.say_select_end = "选好了".into();
        }
        if clip == 44 {
            let cfg = &mut scene.motion.settings;
            cfg.say_wait = "等一等".into();
            cfg.say_move = "出发".into();
            cfg.say_chord = "两只爪".into();
            cfg.say_click = "拍一下".into();
            cfg.say_combo = "再来".into();
        }
        if clip == 40 {
            scene.motion.settings.sharp_turn_deg = 80.;
            scene.motion.settings.say_turn = "转弯啦".into();
            scene.motion.settings.say_stop = "停好啦".into();
        }
        if clip == 46 {
            let cfg = &mut scene.motion.settings;
            cfg.say_text = "进入文字区".into();
            cfg.say_select = "划词中".into();
            cfg.say_select_end = "选好了".into();
        }
        if clip == 47 {
            scene.motion.settings.return_delay = 0.16;
            scene.motion.settings.stop_delay = 0.50;
            scene.motion.settings.resume_hold_s = 0.5;
            scene.motion.settings.say_reposition = "挪一下".into();
        }
        if clip == 53 {
            let cfg = &mut scene.motion.settings;
            cfg.nap_after = 3.;
            cfg.say_wake = "醒啦".into();
            cfg.say_sit = "坐一会".into();
            cfg.say_sleep = "再睡一会".into();
        }
        if clip == 56 {
            scene.motion.settings.long_press = 0.20;
            scene.motion.settings.say_hold = "按住啦".into();
        }
        if clip == 59 {
            let cfg = &mut scene.motion.settings;
            cfg.say_click = "拍一下".into();
            cfg.say_combo = "又一下".into();
            cfg.say_multi = "连环拍".into();
        }
        if clip == 62 {
            let cfg = &mut scene.motion.settings;
            cfg.say_wait = "等一下".into();
            cfg.say_seconds = 2.;
            cfg.say_volume_up = "大声点".into();
            cfg.say_volume_down = "小声点".into();
        }
        if matches!(clip, 58 | 64) {
            scene.motion.set_dpi(168);
        } else if clip >= 15 {
            scene.motion.set_dpi(192);
        }
        let canvas = if clip == 66 {
            224
        } else if matches!(clip, 58 | 64) {
            266
        } else {
            N
        };
        let small_ring = matches!(clip, 58 | 64).then(|| glyph::pixels(56, OCR_NORMAL, "ring"));
        scene.motion.set_scale(canvas as f32 / 190.);
        clips.push((index, count, title, scene.cats[0].name.clone()));
        // Most shots are a desktop crop. For the corner test, all four
        // sides of the output are actual screen edges.
        let margin = if matches!(clip, 8 | 22 | 45) {
            0
        } else {
            N as i32
        };
        let screen = Screen {
            n: canvas,
            rect: RECT {
                left: if matches!(clip, 57 | 60 | 61) {
                    64
                } else {
                    -margin
                },
                top: if matches!(clip, 60 | 61 | 63) {
                    20
                } else if matches!(clip, 15 | 25 | 34 | 36 | 55) {
                    0
                } else {
                    -margin
                },
                right: if matches!(clip, 57 | 60 | 61) {
                    1504
                } else if matches!(clip, 52 | 54) {
                    681
                } else {
                    W as i32 + margin
                },
                bottom: if matches!(clip, 55 | 60 | 61 | 63) {
                    1650
                } else {
                    H as i32 + margin
                },
            },
        };
        let mut place = Placement::default();
        let mut busy_since = None;
        let mut last = sample(clip, 0).pt;
        if matches!(
            clip,
            11 | 12 | 16 | 17 | 24 | 25 | 32 | 33 | 35 | 38 | 50 | 52 | 53 | 54 | 55 | 60 | 61 | 63
        ) {
            if matches!(clip, 25 | 61) {
                let (ex, ey) = screen.edges(last);
                scene.context(false, false, 0, ex, ey);
            }
            for _ in 0..45 * FPS {
                scene.simulate(DT, 0., 0., 0, 0);
            }
        }
        let mut raw = super::Raw::default();
        for tick in 0..count {
            let mut i = sample(clip, tick);
            if clip == 65 {
                // Feed both edges through the same ordered queue used
                // by the desktop and the window preview.
                if i.wheel != 0 {
                    raw.scroll(i.wheel);
                    raw.edge(1, 0);
                    raw.primary_point(true, i.pt);
                } else if matches!(tick, 158 | 222) {
                    raw.edge(0, 1);
                    raw.primary_point(false, i.pt);
                }
                let sample = raw.sample_at(&mut scene.motion, i.pt, i.buttons, false);
                i.buttons = sample.0;
                i.wheel = sample.2;
            }
            let mut over_text = i.role == OCR_IBEAM;
            if clip == 66 {
                match tick {
                    42 => {
                        raw.edge(1, 0);
                        raw.primary_point(true, last);
                        raw.press_text(false);
                    }
                    244 => {
                        raw.edge(0, 1);
                        raw.primary_point(false, i.pt);
                    }
                    _ => {}
                }
                if i.buttons != 0 {
                    raw.primary_move(i.pt);
                }
                let event =
                    raw.sample_at(&mut scene.motion, i.pt, i.buttons, tick != 42 && over_text);
                i.buttons = event.0;
                over_text = event.3;
                scene.motion.repress(event.1);
            }
            let p = i.pt;
            let (ex, ey) = screen.edges_in(p, scene.motion.settings.edge_range);
            scene.context(
                over_text,
                matches!(i.role, OCR_WAIT | OCR_APPSTARTING),
                i.volume,
                ex,
                ey,
            );
            scene.pointer_role(Some(i.role));
            // A pointer-centered camera keeps the entire measured jump
            // visible on the small stage even though it exceeds its height.
            let (dx, dy) = if clip == 16 && tick == 42 {
                (6., -500.)
            } else if clip == 48 && (1..=60).contains(&tick) {
                let y = |frame: usize| (frame as f32 / FPS as f32 * 93.).round();
                (0., 2. * (y(tick) - y(tick - 1)))
            } else if clip == 51 && tick > 0 {
                let (x, y) = slow_corner(tick);
                let (px, py) = slow_corner(tick - 1);
                ((x - px) as f32, (y - py) as f32)
            } else if clip == 54 && tick == 60 {
                (0., 2546.)
            } else if clip == 52 && tick == 60 {
                (710., 1120.)
            } else if clip == 50 && tick == 76 {
                (372., 1044.)
            } else if clip == 35 && tick == 48 {
                (138., 1232.)
            } else if clip == 24 {
                // Same sequence and delays as the 96 DPI trace, projected
                // into a 192 DPI stage with the camera following the mark.
                match tick {
                    30 => (0., -214.),
                    212 => (0., 268.),
                    372 => (394., 0.),
                    532 => (-712., 0.),
                    _ => (0., 0.),
                }
            } else {
                ((p.x - last.x) as f32, (p.y - last.y) as f32)
            };
            if clip == 37 {
                scene.motion.primary_offsets(
                    (48..=224)
                        .contains(&tick)
                        .then(|| crate::pose::vec2((p.x - 116) as f32, 0.)),
                    (tick == 224).then_some(crate::pose::Vec2::ZERO),
                );
            } else if clip == 18 {
                let held = match tick {
                    38..40 => Some(crate::pose::Vec2::ZERO),
                    40..=42 => Some(crate::pose::vec2(363., 5.)),
                    _ => None,
                };
                scene
                    .motion
                    .primary_offsets(held, (tick == 42).then_some(crate::pose::Vec2::ZERO));
            }
            let mut pet = if matches!(clip, 58 | 64) {
                let hz = if clip == 58 { 144 } else { 75 };
                let path = if clip == 58 {
                    retreat_sample
                } else {
                    slow_retreat
                };
                let end = (tick + 1) * hz / FPS;
                let step = 1. / hz as f32;
                for k in tick * hz / FPS + 1..end {
                    let from = path(k - 1);
                    let to = path(k);
                    scene.simulate(step, (to.x - from.x) as f32, (to.y - from.y) as f32, 0, 0);
                }
                let from = path(end - 1);
                scene.body_frame(
                    step,
                    (p.x - from.x) as f32,
                    (p.y - from.y) as f32,
                    0,
                    0,
                    canvas,
                )
            } else {
                scene.body_frame(DT, dx, dy, i.buttons, i.wheel, canvas)
            };
            last = p;
            let at = scene.place(
                &mut place,
                &screen,
                &mut pet,
                Pointer {
                    pt: p,
                    role: Some(i.role),
                    avoid: scene.motion.needs_clearance(),
                },
                DT,
            );
            frames.fill([[237, 242, 240], [234, 240, 247], [245, 240, 232]][skin]);
            if clip == 63 && tick >= 30 {
                frames[..18 * W].fill([221, 229, 227]);
                frames[18 * W..20 * W].fill([151, 173, 165]);
            }
            if clip == 61 || (clip == 60 && tick >= 60) {
                for (row, line) in frames.as_chunks_mut::<W>().0.iter_mut().enumerate() {
                    let right = clip == 61 && tick >= 60;
                    if row < 20 {
                        line.fill([221, 229, 227]);
                    } else if right {
                        line[650..].fill([221, 229, 227]);
                    } else {
                        line[..64].fill([221, 229, 227]);
                    }
                    if (18..20).contains(&row) {
                        line.fill([151, 173, 165]);
                    }
                    if row >= 20 {
                        let edge = if right { 650 } else { 62 };
                        line[edge..edge + 2].fill([151, 173, 165]);
                    }
                }
            }
            if clip == 57 {
                for line in frames.as_chunks_mut::<W>().0 {
                    if tick < 60 {
                        line[650..].fill([221, 229, 227]);
                        line[650..652].fill([151, 173, 165]);
                    } else {
                        line[..64].fill([221, 229, 227]);
                        line[62..64].fill([151, 173, 165]);
                    }
                }
            }
            if matches!(clip, 52 | 54) {
                for line in frames.as_chunks_mut::<W>().0 {
                    line[681..].fill([221, 229, 227]);
                    line[681..683].fill([151, 173, 165]);
                }
            }
            if matches!(clip, 18 | 37) {
                let (center, goal) = if clip == 37 {
                    (if tick < 48 { 116 } else { p.x as usize }, 616)
                } else {
                    (if tick < 40 { 114 } else { 477 }, 477)
                };
                for y in 242..312 {
                    let line = &mut frames[y * W..(y + 1) * W];
                    let corner = 4usize.saturating_sub((y - 242).min(311 - y));
                    line[goal - 89 + corner..goal + 89 - corner].fill([214, 228, 224]);
                    if (248..306).contains(&y) {
                        line[center - 83..center + 83].fill([255; 3]);
                        if (265..289).contains(&y) {
                            line[center - 66..center - 42].fill([39, 134, 115]);
                        }
                        if (268..272).contains(&y) || (282..286).contains(&y) {
                            let end = if y < 275 { 63 } else { 34 };
                            line[center - 27..center + end].fill([162, 191, 184]);
                        }
                    }
                }
            }
            if matches!(clip, 6 | 31 | 46) {
                for row in 260..305 {
                    let line = &mut frames[row * W..(row + 1) * W];
                    line[144..586].fill([255; 3]);
                    if (268..297).contains(&row) {
                        let start = if clip == 6 { 182 } else { 158 };
                        let end = if clip == 46 && tick >= 130 {
                            481
                        } else {
                            p.x.min(567)
                        };
                        line[start..end as usize].fill([171, 211, 248]);
                    }
                }
            }
            if clip == 34 && i.role == OCR_IBEAM {
                for row in 82..127 {
                    let line = &mut frames[row * W..(row + 1) * W];
                    line[278..508].fill([255; 3]);
                    if (90..119).contains(&row) {
                        line[300..p.x as usize].fill([171, 211, 248]);
                    }
                }
            }
            if clip == 66 {
                for (row, line) in frames.as_chunks_mut::<W>().0.iter_mut().enumerate() {
                    if (200..=276).contains(&row) {
                        line[358..684].fill([154, 177, 171]);
                    }
                    if (202..275).contains(&row) {
                        line[360..682].fill([255; 3]);
                        for (a, b) in [(510, 572), (582, 619), (629, 655)] {
                            if (233..243).contains(&row) {
                                line[a..b].fill([188, 205, 202]);
                            }
                        }
                    }
                }
            }
            // The ruler belongs to the background. At the top edge the
            // marker's white outline can reach the very first scanline.
            for row in frames.as_chunks_mut::<W>().0.iter_mut().take(2) {
                row.fill([219, 228, 226]);
                row[..(tick + 1) * W / count].fill([30, 130, 116]);
            }
            let (ox, oy) = if clip == 63 && tick < 30 {
                (0, 1060)
            } else if clip == 60 && tick < 60 {
                (394, 520)
            } else if (clip == 57 && tick < 60) || (clip == 61 && tick >= 60) {
                (854, 0)
            } else if clip == 55 && tick < 60 {
                (364, 1024)
            } else {
                (0, 0)
            };
            blit(&mut frames, &pet, canvas, at.x - ox, at.y - oy);
            let spinning;
            let marker = if matches!(i.role, OCR_WAIT | OCR_APPSTARTING) {
                let elapsed = tick - *busy_since.get_or_insert(tick);
                let time = std::time::Duration::from_secs_f64(elapsed as f64 / FPS as f64);
                spinning = glyph::pixels_at(MARK, i.role, "ring", glyph::BusyClock::phase(time));
                &spinning
            } else {
                busy_since = None;
                &glyphs.iter().find(|(role, _)| *role == i.role).unwrap().1
            };
            let (marker, side) = if let Some(ref ring) = small_ring {
                (ring, 56)
            } else {
                (marker, MARK)
            };
            let half = side as i32 / 2;
            blit(&mut frames, marker, side, p.x - half - ox, p.y - half - oy);
            if !i.note.is_empty() {
                if let Some((_, end, note)) = notes.last_mut()
                    && *note == i.note
                    && *end == index
                {
                    *end += 1;
                } else {
                    notes.push((index, index + 1, i.note));
                }
            }
            out.write_all(frames.as_flattened())
                .map_err(|e| e.to_string())?;
            index += 1;
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    let data = serde_json::json!({
        "width": W, "height": H, "fps": FPS, "frames": index, "clips": clips, "notes": notes
    });
    fs::write(dir.join("replay.json"), data.to_string()).map_err(|e| e.to_string())
}
