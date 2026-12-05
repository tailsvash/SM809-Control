//! SM809 Pro command format, written from scratch from our own captures
//! and tests on the real mouse.
//!
//! Every setting is sent as a 136-byte feature report with report id 6.
//! The payload is 30 bytes: [type, seq, sub, ...data], padded with 0xFF.
//! A checksum byte, (6 + sum of the 30 bytes) & 0xFF, is inserted at index 3,
//! making 31 bytes after the report id. Reading feature report 6 back
//! returns [6, 1, ...] when the mouse accepted the command.

use serde::{Deserialize, Serialize};

pub const VID: u16 = 0x04F3;
/// The SM809 Pro 2.4G dongle we developed and tested on.
pub const PID_DONGLE: u16 = 0x809F;
/// A second dongle ID reported by another owner's SM809 (Linux: "2.4G_Wireless_mouse").
/// Not trusted automatically: it must pass the safety gate in gate.rs first.
pub const PID_DONGLE_ALT: u16 = 0x026F;

/// Every USB ID the app will ever talk to. `true` = hardware we tested ourselves;
/// `false` = must pass the safety gate (descriptor match + sane status) before any write.
pub const SUPPORTED: &[(u16, bool)] = &[(PID_DONGLE, true), (PID_DONGLE_ALT, false)];
pub const FEATURE_LEN: usize = 136;

pub const CMD_BUTTONS: u8 = 1;
pub const CMD_DPI: u8 = 2;
pub const CMD_DPI_COLORS: u8 = 3;
pub const CMD_LIGHTING: u8 = 6;

/// Build the full 136-byte feature report for a 30-byte (or shorter) payload.
pub fn build_report(payload: &[u8]) -> [u8; FEATURE_LEN] {
    let mut data: Vec<u8> = payload.to_vec();
    data.truncate(30);
    while data.len() < 30 {
        data.push(0xFF);
    }
    let mut sum: u32 = 6;
    for b in &data {
        sum += *b as u32;
    }
    data.insert(3, (sum & 0xFF) as u8);
    let mut out = [0u8; FEATURE_LEN];
    out[0] = 6;
    out[1..1 + data.len()].copy_from_slice(&data);
    out
}

// ---------------------------------------------------------------- lighting

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lighting {
    pub mode: u8,
    pub color: [u8; 3],
}

impl Default for Lighting {
    fn default() -> Self {
        Self { mode: 5, color: [255, 0, 0] }
    }
}

pub const LIGHT_SOLID: u8 = 15;

/// (mode number, plain name). The SM809 page offers no brightness or speed
/// for any of these; only solid color takes a color.
pub const LIGHT_MODES: &[(u8, &str)] = &[
    (0, "Off"),
    (1, "Stars twinkle"),
    (2, "Colorful streaming"),
    (3, "Seven-color stretch"),
    (4, "Seven-color flashing"),
    (5, "Colorful breath (factory)"),
    (6, "Seven-color explosion flash"),
    (7, "Colorful coverage"),
    (15, "Solid color"),
];

pub fn light_mode_name(m: u8) -> &'static str {
    LIGHT_MODES.iter().find(|(n, _)| *n == m).map(|(_, s)| *s).unwrap_or("Unknown")
}

pub fn lighting_payload(seq: u8, l: &Lighting) -> Vec<u8> {
    // [6, seq, 1, 255, mode, brightness<<4|speed (0), direction (0), r, g, b]
    let mut d = vec![CMD_LIGHTING, seq, 1, 0xFF, l.mode, 0, 0];
    if l.mode == LIGHT_SOLID {
        d.extend_from_slice(&l.color);
    }
    d
}

// ---------------------------------------------------------------- DPI

pub const DPI_MIN: u32 = 100;
pub const DPI_MAX: u32 = 24000; // what the official page allows for this sensor (3311)
pub const DPI_STEP: u32 = 100;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dpi {
    /// how many stages are switched on (1..=8), always the first N
    pub stages: u8,
    pub values: [u32; 8],
    pub colors: [[u8; 3]; 8],
}

pub const FACTORY_DPI_VALUES: [u32; 8] = [1200, 1600, 2400, 3200, 6400, 16000, 12000, 12000];
pub const FACTORY_DPI_COLORS: [[u8; 3]; 8] = [
    [0xff, 0x00, 0x00],
    [0x00, 0x00, 0xff],
    [0x00, 0xff, 0x00],
    [0xff, 0xff, 0x00],
    [0x00, 0xff, 0xff],
    [0xff, 0x00, 0xff],
    [0xea, 0x5e, 0x56],
    [0xea, 0x5e, 0x56],
];

impl Default for Dpi {
    fn default() -> Self {
        Self { stages: 6, values: FACTORY_DPI_VALUES, colors: FACTORY_DPI_COLORS }
    }
}

pub fn clamp_dpi(v: u32) -> u32 {
    let v = v.clamp(DPI_MIN, DPI_MAX);
    (v / DPI_STEP) * DPI_STEP
}

/// sub = 2 for X, 18 for Y. `current` is the stage index to stay on.
pub fn dpi_payload(seq: u8, sub: u8, current: u8, d: &Dpi) -> Vec<u8> {
    let stages = d.stages.clamp(1, 8);
    let current = current.min(stages - 1);
    let mut mask: u8 = 0;
    for i in 0..stages {
        mask |= 1 << i;
    }
    let mut p = vec![CMD_DPI, seq, sub, current, mask];
    for i in 0..8u8 {
        let raw: i32 = if i < stages { (clamp_dpi(d.values[i as usize]) / 100) as i32 - 1 } else { -1 };
        p.push((raw & 0xFF) as u8);
        p.push(((raw >> 8) & 0xFF) as u8);
    }
    p
}

pub fn dpi_colors_payload(seq: u8, d: &Dpi) -> Vec<u8> {
    let mut p = vec![CMD_DPI_COLORS, seq, 1];
    for c in &d.colors {
        p.extend_from_slice(c);
    }
    p
}

// ---------------------------------------------------------------- buttons

/// A button action is three bytes as the mouse stores it.
pub type Code = [u8; 3];

/// Physical button number (1..=18) for each slot in the two packets.
pub const BUTTON_ORDER: [usize; 18] = [11, 12, 13, 14, 15, 9, 10, 0, 1, 2, 3, 4, 5, 8, 6, 7, 16, 17];

/// Factory map, index = button number - 1.
pub const FACTORY_BUTTONS: [Code; 18] = [
    [112, 8, 7],   // 1  Win+D
    [112, 0, 31],  // 2  key 2
    [112, 0, 32],  // 3  key 3
    [16, 16, 0],   // 4  Forward
    [112, 0, 34],  // 5  key 5
    [112, 0, 35],  // 6  key 6
    [112, 0, 36],  // 7  key 7
    [112, 0, 37],  // 8  key 8
    [16, 8, 0],    // 9  Back
    [48, 16, 2],   // 10 factory special (repeat type)
    [128, 148, 1], // 11 My Computer
    [16, 1, 0],    // 12 Left click
    [16, 2, 0],    // 13 Right click
    [16, 4, 0],    // 14 Middle click
    [64, 2, 0],    // 15 DPI +
    [64, 3, 0],    // 16 DPI -
    [16, 32, 0],   // 17 Wheel up
    [16, 64, 0],   // 18 Wheel down
];

/// Buttons that are the main clicks (index = button number - 1).
pub const LEFT_CLICK_BUTTON: usize = 11;
pub const MAIN_CLICK_BUTTONS: [usize; 3] = [11, 12, 13];

pub fn button_payloads(seq1: u8, seq2: u8, map: &[Code; 18]) -> (Vec<u8>, Vec<u8>) {
    let mut p1 = vec![CMD_BUTTONS, seq1, 2];
    for &k in &BUTTON_ORDER[0..9] {
        p1.extend_from_slice(&map[k]);
    }
    let mut p2 = vec![CMD_BUTTONS, seq2, 18];
    for &k in &BUTTON_ORDER[9..18] {
        p2.extend_from_slice(&map[k]);
    }
    (p1, p2)
}

/// True for codes that make the mouse repeat clicks on its own (fire key,
/// triple fire, and similar). The app never offers these (anti-cheat rule).
pub fn is_rapid_fire(c: &Code) -> bool {
    c[0] == 48
}

pub fn modifier_text(m: u8) -> String {
    let mut v = Vec::new();
    if m & 1 != 0 { v.push("Ctrl"); }
    if m & 2 != 0 { v.push("Shift"); }
    if m & 4 != 0 { v.push("Alt"); }
    if m & 8 != 0 { v.push("Win"); }
    v.join("+")
}

/// Keyboard keys: (HID usage, name)
pub const KEYS: &[(u8, &str)] = &[
    (4, "A"), (5, "B"), (6, "C"), (7, "D"), (8, "E"), (9, "F"), (10, "G"), (11, "H"), (12, "I"),
    (13, "J"), (14, "K"), (15, "L"), (16, "M"), (17, "N"), (18, "O"), (19, "P"), (20, "Q"),
    (21, "R"), (22, "S"), (23, "T"), (24, "U"), (25, "V"), (26, "W"), (27, "X"), (28, "Y"),
    (29, "Z"), (30, "1"), (31, "2"), (32, "3"), (33, "4"), (34, "5"), (35, "6"), (36, "7"),
    (37, "8"), (38, "9"), (39, "0"), (40, "Enter"), (41, "Esc"), (42, "Backspace"), (43, "Tab"),
    (44, "Space"), (45, "-"), (46, "="), (47, "["), (48, "]"), (49, "\\"), (51, ";"), (52, "'"),
    (53, "`"), (54, ","), (55, "."), (56, "/"), (57, "Caps Lock"), (58, "F1"), (59, "F2"),
    (60, "F3"), (61, "F4"), (62, "F5"), (63, "F6"), (64, "F7"), (65, "F8"), (66, "F9"),
    (67, "F10"), (68, "F11"), (69, "F12"), (70, "Print Screen"), (71, "Scroll Lock"),
    (72, "Pause"), (73, "Insert"), (74, "Home"), (75, "Page Up"), (76, "Delete"), (77, "End"),
    (78, "Page Down"), (79, "Right Arrow"), (80, "Left Arrow"), (81, "Down Arrow"),
    (82, "Up Arrow"), (83, "Num Lock"), (84, "Num /"), (85, "Num *"), (86, "Num -"),
    (87, "Num +"), (88, "Num Enter"), (89, "Num 1"), (90, "Num 2"), (91, "Num 3"), (92, "Num 4"),
    (93, "Num 5"), (94, "Num 6"), (95, "Num 7"), (96, "Num 8"), (97, "Num 9"), (98, "Num 0"),
    (99, "Num ."), (101, "Menu"),
];

pub fn key_name(k: u8) -> String {
    KEYS.iter().find(|(c, _)| *c == k).map(|(_, n)| n.to_string()).unwrap_or(format!("Key #{k}"))
}

/// Ready-made actions shown in the picker (no rapid-fire entries on purpose).
pub const PRESETS: &[(&str, &str, Code)] = &[
    ("Mouse", "Left click", [16, 1, 0]),
    ("Mouse", "Right click", [16, 2, 0]),
    ("Mouse", "Middle click", [16, 4, 0]),
    ("Mouse", "Back", [16, 8, 0]),
    ("Mouse", "Forward", [16, 16, 0]),
    ("Mouse", "Wheel up", [16, 32, 0]),
    ("Mouse", "Wheel down", [16, 64, 0]),
    ("DPI", "DPI +", [64, 2, 0]),
    ("DPI", "DPI -", [64, 3, 0]),
    ("DPI", "DPI cycle", [64, 1, 0]),
    ("Media", "Media player", [128, 131, 1]),
    ("Media", "Previous track", [128, 182, 0]),
    ("Media", "Next track", [128, 181, 0]),
    ("Media", "Stop", [128, 183, 0]),
    ("Media", "Play / Pause", [128, 205, 0]),
    ("Media", "Mute", [128, 226, 0]),
    ("Media", "Volume up", [128, 233, 0]),
    ("Media", "Volume down", [128, 234, 0]),
    ("Media", "Email", [128, 138, 1]),
    ("Media", "Calculator", [128, 146, 1]),
    ("Media", "My Computer", [128, 148, 1]),
    ("Shortcut", "Copy (Ctrl+C)", [112, 1, 6]),
    ("Shortcut", "Paste (Ctrl+V)", [112, 1, 25]),
    ("Shortcut", "Cut (Ctrl+X)", [112, 1, 27]),
    ("Shortcut", "Select all (Ctrl+A)", [112, 1, 4]),
    ("Shortcut", "Undo (Ctrl+Z)", [112, 1, 29]),
    ("Shortcut", "Save (Ctrl+S)", [112, 1, 22]),
    ("Shortcut", "Show desktop (Win+D)", [112, 8, 7]),
    ("Other", "Lighting on/off", [96, 4, 0]),
    ("Other", "Disable button", [96, 0, 0]),
];

pub fn code_name(c: &Code) -> String {
    if let Some((_, n, _)) = PRESETS.iter().find(|(_, _, p)| p == c) {
        return n.to_string();
    }
    match c[0] {
        112 => {
            let m = modifier_text(c[1]);
            if m.is_empty() { format!("Key {}", key_name(c[2])) } else { format!("{m}+{}", key_name(c[2])) }
        }
        48 => "Repeat/fire key (factory special)".into(),
        80 => format!("DPI lock {}", (c[1] as u32 + 1) * 100),
        _ => format!("Custom ({}, {}, {})", c[0], c[1], c[2]),
    }
}

pub fn button_label(i: usize) -> String {
    let factory = code_name(&FACTORY_BUTTONS[i]);
    format!("Button {} (factory: {})", i + 1, factory)
}

// ---------------------------------------------------------------- status

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub link: u8,
    pub dpi_stage: u8,
    pub rate: u8,
    pub battery: u8,
    pub battery_status: u8,
    pub light_mode: u8,
    pub max_rate: u8,
    pub sensor: u8,
}

/// Parse input report 4. `r[0]` must be the report id 4.
pub fn parse_status(r: &[u8]) -> Option<Status> {
    if r.len() < 10 || r[0] != 4 {
        return None;
    }
    Some(Status {
        link: r[1],
        dpi_stage: r[2],
        rate: r[3],
        battery: r[4],
        battery_status: r[5],
        light_mode: r[6],
        max_rate: r[8],
        sensor: r[9],
    })
}

pub fn rate_hz(code: u8) -> Option<u32> {
    match code {
        8 => Some(125),
        4 => Some(250),
        2 => Some(500),
        1 => Some(1000),
        17 => Some(2000),
        18 => Some(4000),
        20 => Some(8000),
        _ => None,
    }
}

/// Does a status answer look like a real SM809 Pro? Used as the last step of the
/// safety gate for any dongle ID we have not tested ourselves. Nothing is written
/// until this passes. The sensor must be the PixArt 3311 (0x11) because the DPI
/// numbers we send are encoded for that sensor.
pub fn status_is_sane(s: &Status) -> Result<(), String> {
    if s.link > 1 {
        return Err(format!("connection value {} is not 0 or 1", s.link));
    }
    if s.battery > 100 {
        return Err(format!("battery value {} is above 100", s.battery));
    }
    if s.battery_status > 2 {
        return Err(format!("battery state {} is not known", s.battery_status));
    }
    if s.dpi_stage > 7 {
        return Err(format!("DPI stage {} is out of range", s.dpi_stage));
    }
    if rate_hz(s.rate).is_none() || rate_hz(s.max_rate).is_none() {
        return Err(format!("polling rate codes {}/{} are not known", s.rate, s.max_rate));
    }
    if !LIGHT_MODES.iter().any(|(n, _)| *n == s.light_mode) {
        return Err(format!("lighting mode {} is not known", s.light_mode));
    }
    if s.sensor != 0x11 {
        return Err(format!("sensor code 0x{:02X} is not the PixArt 3311 this app is built for", s.sensor));
    }
    Ok(())
}

/// Does this USB ID get button writes? Only the tested 809F family does. The 026F
/// family has 16 button slots, not 18, and its button format is not confirmed yet,
/// so Buttons and Factory Reset stay off for it.
pub fn buttons_allowed_for(pid: u16) -> bool {
    pid == PID_DONGLE
}

/// What a write should have changed in the status the mouse reports back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Expect {
    pub light_mode: Option<u8>,
    pub dpi_stage: Option<u8>,
    pub rate: Option<u8>,
}

impl Expect {
    pub fn is_empty(&self) -> bool {
        self.light_mode.is_none() && self.dpi_stage.is_none() && self.rate.is_none()
    }
}

/// Result of comparing the status read back after a write with what we expected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Judgement {
    /// Everything we expected shows up, and at least one value really changed.
    Confirmed(String),
    /// The values match, but they already matched before the write, so the write
    /// can't be told apart from "nothing happened".
    Unproven(String),
    /// The mouse still reports something different.
    Differs(String),
}

/// Compare the status after a write (`after`) with what was expected. `before` is the
/// status read just before the write, if that read worked.
pub fn judge(exp: &Expect, before: Option<&Status>, after: &Status) -> Judgement {
    let mut wrong: Vec<String> = Vec::new();
    let mut proven: Vec<&str> = Vec::new();
    let mut matched: Vec<&str> = Vec::new();
    let mut check = |name: &'static str, want: Option<u8>, got: u8, was: Option<u8>, show: &dyn Fn(u8) -> String| {
        if let Some(w) = want {
            if got != w {
                wrong.push(format!("{name} is {} but should be {}", show(got), show(w)));
            } else {
                matched.push(name);
                if was.map(|b| b != w).unwrap_or(false) {
                    proven.push(name);
                }
            }
        }
    };
    check("lighting effect", exp.light_mode, after.light_mode, before.map(|b| b.light_mode), &|v| light_mode_name(v).replace(" (factory)", ""));
    check("DPI stage", exp.dpi_stage, after.dpi_stage, before.map(|b| b.dpi_stage), &|v| format!("stage {}", v as u32 + 1));
    check("polling rate", exp.rate, after.rate, before.map(|b| b.rate), &|v| rate_hz(v).map(|h| format!("{h} Hz")).unwrap_or(format!("code {v}")));
    if !wrong.is_empty() {
        return Judgement::Differs(wrong.join("; "));
    }
    if !proven.is_empty() {
        Judgement::Confirmed(proven.join(", "))
    } else {
        Judgement::Unproven(matched.join(", "))
    }
}

pub fn sensor_name(s: u8) -> String {
    match s {
        0x11 => "PixArt 3311".into(),
        other => format!("Unknown (0x{other:02X})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn sane_status_gate() {
        let base = parse_status(&[4, 1, 0, 1, 100, 0, 5, 0, 1, 0x11]).unwrap();
        assert!(status_is_sane(&base).is_ok());
        let mut s = base; s.battery = 101; assert!(status_is_sane(&s).is_err());
        let mut s = base; s.link = 2; assert!(status_is_sane(&s).is_err());
        let mut s = base; s.rate = 99; assert!(status_is_sane(&s).is_err());
        let mut s = base; s.light_mode = 9; assert!(status_is_sane(&s).is_err());
        let mut s = base; s.sensor = 0x20; assert!(status_is_sane(&s).is_err());
        let mut s = base; s.dpi_stage = 8; assert!(status_is_sane(&s).is_err());
    }

    fn st(mode: u8, stage: u8, rate: u8) -> Status {
        Status { link: 1, dpi_stage: stage, rate, battery: 80, battery_status: 0, light_mode: mode, max_rate: 1, sensor: 0x11 }
    }

    #[test]
    fn readback_confirms_a_real_change() {
        let exp = Expect { light_mode: Some(3), ..Default::default() };
        let j = judge(&exp, Some(&st(5, 0, 1)), &st(3, 0, 1));
        assert_eq!(j, Judgement::Confirmed("lighting effect".into()));
    }

    #[test]
    fn readback_flags_a_write_that_did_not_take() {
        let exp = Expect { light_mode: Some(3), ..Default::default() };
        match judge(&exp, Some(&st(5, 0, 1)), &st(5, 0, 1)) {
            Judgement::Differs(m) => assert!(m.contains("lighting effect"), "{m}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn readback_does_not_claim_proof_when_nothing_could_change() {
        // mode already was 3 before: a match proves nothing
        let exp = Expect { light_mode: Some(3), ..Default::default() };
        assert!(matches!(judge(&exp, Some(&st(3, 0, 1)), &st(3, 0, 1)), Judgement::Unproven(_)));
        // no "before" reading: also not proof
        assert!(matches!(judge(&exp, None, &st(3, 0, 1)), Judgement::Unproven(_)));
    }

    #[test]
    fn readback_checks_stage_and_rate_too() {
        let exp = Expect { dpi_stage: Some(0), rate: Some(2), ..Default::default() };
        assert!(matches!(judge(&exp, Some(&st(5, 2, 1)), &st(5, 0, 2)), Judgement::Confirmed(_)));
        assert!(matches!(judge(&exp, Some(&st(5, 2, 1)), &st(5, 2, 2)), Judgement::Differs(_)));
        assert!(matches!(judge(&exp, Some(&st(5, 2, 1)), &st(5, 0, 1)), Judgement::Differs(_)));
        assert!(Expect::default().is_empty());
    }

    #[test]
    fn only_the_tested_dongle_gets_button_writes() {
        assert!(buttons_allowed_for(0x809F));
        assert!(!buttons_allowed_for(0x026F));
        assert!(!buttons_allowed_for(0x0000));
    }

    #[test]
    fn only_two_ids_supported() {
        assert_eq!(SUPPORTED.len(), 2);
        assert!(SUPPORTED.iter().any(|(p, known)| *p == 0x809F && *known));
        assert!(SUPPORTED.iter().any(|(p, known)| *p == 0x026F && !*known));
    }

    #[test]
    fn checksum_matches_test2_solid_red() {
        // Test2 on the real mouse: Light 8 15 (255,0,0)
        let r = build_report(&lighting_payload(8, &Lighting { mode: 15, color: [255, 0, 0] }));
        // sum = 6 + 6+8+1+255+15+0+0+255+0+0 + 20*255
        let mut s: u32 = 6 + 6 + 8 + 1 + 255 + 15 + 255;
        s += 20 * 255;
        assert_eq!(r[0], 6);
        assert_eq!(&r[1..4], &[6, 8, 1]);
        assert_eq!(r[4], (s & 255) as u8);
        assert_eq!(&r[5..12], &[255, 15, 0, 0, 255, 0, 0]);
        assert_eq!(r[12], 255);
        assert_eq!(r[31], 255);
        assert_eq!(r[32], 0);
    }

    #[test]
    fn dpi_matches_test5() {
        let d = Dpi { stages: 6, values: [400, 1600, 2400, 3200, 6400, 16000, 0, 0], colors: FACTORY_DPI_COLORS };
        let p = dpi_payload(20, 2, 0, &d);
        assert_eq!(&p[..5], &[2, 20, 2, 0, 63]);
        assert_eq!(&p[5..7], &[3, 0]);
        assert_eq!(&p[15..17], &[159, 0]);
        assert_eq!(&p[17..21], &[255, 255, 255, 255]);
        assert_eq!(p.len(), 21);
    }

    #[test]
    fn buttons_match_test4_factory() {
        let (p1, p2) = button_payloads(14, 15, &FACTORY_BUTTONS);
        assert_eq!(p1.len(), 30);
        assert_eq!(p2.len(), 30);
        // first slot is button 12 (left click), first slot of packet 2 is button 3 (key 3)
        assert_eq!(&p1[..6], &[1, 14, 2, 16, 1, 0]);
        assert_eq!(&p2[..6], &[1, 15, 18, 112, 0, 32]);
        let _ = hex(&p1);
    }

    #[test]
    fn colors_payload_len() {
        let p = dpi_colors_payload(10, &Dpi::default());
        assert_eq!(p.len(), 27);
        assert_eq!(&p[3..6], &[255, 0, 0]);
    }

    #[test]
    fn status_baseline() {
        let s = parse_status(&[4, 1, 0, 1, 0x64, 0, 5, 0, 1, 0x11]).unwrap();
        assert_eq!(s.battery, 100);
        assert_eq!(rate_hz(s.rate), Some(1000));
        assert_eq!(s.light_mode, 5);
    }

    #[test]
    fn presets_have_no_rapid_fire() {
        assert!(PRESETS.iter().all(|(_, _, c)| !is_rapid_fire(c)));
    }
}
