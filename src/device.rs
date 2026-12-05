//! Talks to the mouse on a worker thread so the window never freezes.
//! Only ever opens devices with VID 04F3 and a PID listed in `proto::SUPPORTED`.
//! 809F is the dongle we tested; any other listed ID must pass the safety gate
//! (see gate.rs) and return a sane status before a single write is allowed.

use crate::gate;
use crate::proto::{self, Code, Dpi, Lighting, Status};
use hidapi::{HidApi, HidDevice};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

pub enum Request {
    ReadStatus,
    SetLighting(Lighting),
    SetDpiColors(Dpi),
    /// values + which stage to stay on
    SetDpiValues(Dpi, u8),
    SetButtons(Box<[Code; 18]>),
    /// Lighting, DPI values, DPI colors, buttons, all at once
    ApplyAll { lighting: Lighting, dpi: Dpi, buttons: Box<[Code; 18]> },
}

/// Which dongle was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detected {
    pub pid: u16,
    pub product: String,
    /// true = the dongle we tested ourselves (809F)
    pub known: bool,
    /// true = passed the descriptor check and a sane status read, writes allowed
    pub verified: bool,
}

impl Detected {
    pub fn buttons_allowed(&self) -> bool {
        proto::buttons_allowed_for(self.pid)
    }

    pub fn id_text(&self) -> String {
        format!("{:04X}:{:04X}", proto::VID, self.pid)
    }
}

/// How sure we are that a write reached the mouse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verify {
    /// The status read back shows the change (note says what).
    Confirmed(String),
    /// Sent fine, but the mouse can't report this back (or the readback proves nothing).
    Unconfirmed(String),
    /// Sent, but the status read back still shows the old value.
    Mismatch(String),
}

pub enum Reply {
    Status {
        detected: Option<Detected>,
        /// the gate said no: this mouse is not supported, nothing was written
        unsupported: bool,
        result: Result<Status, String>,
    },
    Done { what: String, result: Result<Verify, String> },
}

pub struct Worker {
    tx: Sender<Request>,
    pub rx: Receiver<Reply>,
}

impl Worker {
    pub fn start(ctx: eframe::egui::Context) -> Self {
        let (tx, req_rx) = channel::<Request>();
        let (rep_tx, rx) = channel::<Reply>();
        thread::spawn(move || {
            let mut conn = Conn::new();
            while let Ok(req) = req_rx.recv() {
                let reply = conn.handle(req);
                if rep_tx.send(reply).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self { tx, rx }
    }

    pub fn send(&self, r: Request) {
        let _ = self.tx.send(r);
    }
}

/// One-off read-only status check (used by `--check`).
pub fn check_status() -> Result<(Detected, Status), String> {
    let mut c = Conn::new();
    let r = c.read_status();
    match (c.detected.clone(), r) {
        (Some(d), Ok(s)) => Ok((d, s)),
        (_, Err(e)) => Err(e),
        (None, Ok(_)) => Err("no mouse info".into()),
    }
}

fn read_descriptor(dev: &HidDevice) -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; 4096];
    let n = dev.get_report_descriptor(&mut buf).map_err(|e| format!("could not read the mouse's report list: {e}"))?;
    buf.truncate(n);
    Ok(buf)
}


pub const BUTTONS_OFF: &str = "Button remapping isn't confirmed for this mouse model yet, so it's off to keep your buttons safe. Use the official SOLAKAKA web driver to restore buttons.";

fn refusal(why: &str) -> String {
    format!("This mouse isn't supported yet. Nothing was written to it. (It differs from the SM809 Pro: {why}.)")
}

struct Opened {
    detected: Detected,
    feat: HidDevice,
    input: HidDevice,
}

struct Fail {
    msg: String,
    unsupported: bool,
    detected: Option<Detected>,
}

impl Fail {
    fn plain(msg: String, detected: Option<Detected>) -> Self {
        Fail { msg, unsupported: false, detected }
    }
    fn refused(why: &str, detected: Option<Detected>) -> Self {
        Fail { msg: refusal(why), unsupported: true, detected }
    }
}

/// Find the dongle and open its settings and status channels. For any ID other
/// than the tested 809F, the report descriptor must match first (gate.rs).
fn locate(api: &mut HidApi) -> Result<Opened, Fail> {
    api.refresh_devices().map_err(|e| Fail::plain(format!("Could not list USB devices: {e}"), None))?;
    // Hard lock: only IDs in proto::SUPPORTED, in that order of preference.
    let mut found: Option<(u16, bool)> = None;
    for (pid, known) in proto::SUPPORTED {
        if api.device_list().any(|d| d.vendor_id() == proto::VID && d.product_id() == *pid) {
            found = Some((*pid, *known));
            break;
        }
    }
    let (pid, known) = found.ok_or_else(|| {
        Fail::plain("SM809 not found. Is the 2.4G dongle plugged in and the mouse switched to 2.4G?".into(), None)
    })?;
    let product = api
        .device_list()
        .find(|d| d.vendor_id() == proto::VID && d.product_id() == pid)
        .and_then(|d| d.product_string().map(|s| s.to_string()))
        .unwrap_or_default();
    let detected = Detected { pid, product, known, verified: known };
    let det = Some(detected.clone());

    // Windows: one device path per collection (COL04 status, COL05 features).
    // Linux: one hidraw node per USB interface carries every collection.
    let mut feat_path = None;
    let mut input_path = None;
    let mut nodes: Vec<std::ffi::CString> = Vec::new();
    for d in api.device_list() {
        if d.vendor_id() != proto::VID || d.product_id() != pid {
            continue;
        }
        let path = d.path().to_string_lossy().to_lowercase();
        if path.contains("col05") && d.interface_number() == 1 {
            feat_path = Some(d.path().to_owned());
        } else if path.contains("col04") && d.interface_number() == 1 {
            input_path = Some(d.path().to_owned());
        } else if !path.contains("col0") && (d.interface_number() == 1 || (!known && !cfg!(windows))) {
            // Linux hidraw node. The tested dongle is always interface 1; for an
            // untested ID we look at every node and let the descriptor check choose.
            nodes.push(d.path().to_owned());
        }
    }

    let open_err = |e: hidapi::HidError, what: &str| format!("Could not open the mouse {what} channel: {e}");
    if let (Some(f), Some(i)) = (feat_path, input_path) {
        let feat = api.open_path(&f).map_err(|e| Fail::plain(open_err(e, "settings"), det.clone()))?;
        let input = api.open_path(&i).map_err(|e| Fail::plain(open_err(e, "status"), det.clone()))?;
        if !known {
            let verdict = read_descriptor(&feat)
                .and_then(|a| read_descriptor(&input).map(|b| vec![a, b]))
                .and_then(|d| gate::check(&d).map(|_| ()));
            if let Err(why) = verdict {
                return Err(Fail::refused(&why, det));
            }
        }
        return Ok(Opened { detected, feat, input });
    }
    if nodes.is_empty() {
        return Err(Fail::refused("the dongle does not have the same control channels as an SM809 Pro", det));
    }
    let mut first_why: Option<String> = None;
    let mut open_problem: Option<String> = None;
    for p in &nodes {
        let dev = match api.open_path(p) {
            Ok(d) => d,
            Err(e) => {
                open_problem.get_or_insert(open_err(e, "settings"));
                continue;
            }
        };
        if !known {
            if let Err(why) = read_descriptor(&dev).and_then(|d| gate::check(&[d]).map(|_| ())) {
                first_why.get_or_insert(why);
                continue;
            }
        }
        let input = api.open_path(p).map_err(|e| Fail::plain(open_err(e, "status"), det.clone()))?;
        return Ok(Opened { detected, feat: dev, input });
    }
    if let Some(why) = first_why {
        return Err(Fail::refused(&why, det));
    }
    Err(Fail::plain(open_problem.unwrap_or_else(|| "Could not open the mouse.".into()), det))
}

struct Conn {
    api: Option<HidApi>,
    /// feature collection (COL05 on Windows)
    feat: Option<HidDevice>,
    /// input collection (COL04 on Windows); on Linux the same node as feat
    input: Option<HidDevice>,
    seq: u8,
    detected: Option<Detected>,
    /// the gate (or a sane-status check) refused this mouse
    unsupported: bool,
    /// writes are allowed: always for 809F, only after descriptor match + sane status for others
    unlocked: bool,
    /// true while every command sent in the current request got the "01" answer on report 6.
    /// This is only a hint: it is never used as proof that the mouse applied a change.
    ack_seen: bool,
}

impl Conn {
    fn new() -> Self {
        Self { api: None, feat: None, input: None, seq: 30, detected: None, unsupported: false, unlocked: false, ack_seen: true }
    }

    fn next_seq(&mut self) -> u8 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    fn open(&mut self) -> Result<(), String> {
        if self.feat.is_some() {
            return Ok(());
        }
        self.detected = None;
        self.unsupported = false;
        self.unlocked = false;
        if self.api.is_none() {
            self.api = Some(HidApi::new().map_err(|e| format!("HID system not available: {e}"))?);
        }
        let api = self.api.as_mut().unwrap();
        match locate(api) {
            Ok(o) => {
                self.unlocked = o.detected.known;
                self.detected = Some(o.detected);
                self.feat = Some(o.feat);
                self.input = Some(o.input);
                Ok(())
            }
            Err(f) => {
                self.detected = f.detected;
                self.unsupported = f.unsupported;
                Err(f.msg)
            }
        }
    }

    /// The gate said no after the status read. Close everything and build the message.
    fn refuse(&mut self, why: String) -> String {
        self.unsupported = true;
        self.close();
        refusal(&why)
    }

    fn close(&mut self) {
        self.feat = None;
        self.input = None;
        self.unlocked = false;
    }

    fn read_status(&mut self) -> Result<Status, String> {
        let s = self.read_status_raw()?;
        if let Some(d) = self.detected.clone() {
            if !d.known {
                if let Err(why) = proto::status_is_sane(&s) {
                    if s.link == 0 {
                        // A sleeping mouse may report empty values; that is not a verdict on the hardware.
                        self.close();
                        return Err("The dongle is there, but the mouse looks asleep. Move it and press Refresh. Changes stay switched off until a real status is read.".into());
                    }
                    self.close();
                    return Err(self.refuse(format!("its status answer does not look right: {why}")));
                }
                self.unlocked = true;
                self.detected = Some(Detected { verified: true, ..d });
            }
        }
        Ok(s)
    }

    fn read_status_raw(&mut self) -> Result<Status, String> {
        self.open()?;
        let input = self.input.as_ref().unwrap();
        // throw away any old queued status reports
        let mut junk = [0u8; 64];
        for _ in 0..32 {
            match input.read_timeout(&mut junk, 0) {
                Ok(0) => break,
                Ok(_) => continue,
                Err(_) => break,
            }
        }
        let mut b = [0u8; proto::FEATURE_LEN];
        b[0] = 5;
        self.feat
            .as_ref()
            .unwrap()
            .get_feature_report(&mut b)
            .map_err(|e| format!("Status request failed: {e}"))?;
        let deadline = std::time::Instant::now() + Duration::from_millis(2000);
        let mut r = [0u8; 64];
        while std::time::Instant::now() < deadline {
            let n = input.read_timeout(&mut r, 250).map_err(|e| format!("Status read failed: {e}"))?;
            if n >= 10 {
                if let Some(s) = proto::parse_status(&r[..n]) {
                    return Ok(s);
                }
            }
        }
        Err("The mouse did not answer the status request. Is it awake? Move it and try again.".into())
    }

    /// Send one command. The "01" answer on report 6 is only a hint (it is not a reliable
    /// success signal), so a missing answer re-sends up to 3 times but is never an error
    /// by itself; real success is judged by reading the status back (see `verify`).
    fn send(&mut self, payload: Vec<u8>) -> Result<(), String> {
        self.open()?;
        // Last line of defence: never write unless the mouse is verified.
        if !self.unlocked {
            return Err("Blocked: this mouse has not been verified as an SM809 Pro yet, so nothing is written to it.".into());
        }
        let report = proto::build_report(&payload);
        let feat = self.feat.as_ref().unwrap();
        let mut last_err = String::new();
        let mut sent_ok = false;
        let mut seen = false;
        for attempt in 0..3u64 {
            if attempt > 0 {
                thread::sleep(Duration::from_millis(100 + attempt * 50));
            }
            if let Err(e) = feat.send_feature_report(&report) {
                last_err = format!("Sending failed: {e}");
                continue;
            }
            sent_ok = true;
            thread::sleep(Duration::from_millis(60));
            let mut ack = [0u8; proto::FEATURE_LEN];
            ack[0] = 6;
            if feat.get_feature_report(&mut ack).is_ok() && ack[1] == 1 {
                seen = true;
                break;
            }
        }
        if !sent_ok {
            return Err(if last_err.is_empty() { "The command could not be sent.".into() } else { last_err });
        }
        self.ack_seen &= seen;
        Ok(())
    }

    fn set_lighting(&mut self, l: &Lighting) -> Result<(), String> {
        let s = self.next_seq();
        self.send(proto::lighting_payload(s, l))
    }

    fn set_dpi_colors(&mut self, d: &Dpi) -> Result<(), String> {
        let s = self.next_seq();
        self.send(proto::dpi_colors_payload(s, d))
    }

    fn set_dpi_values(&mut self, d: &Dpi, current: u8) -> Result<(), String> {
        let s = self.next_seq();
        self.send(proto::dpi_payload(s, 2, current, d))?;
        thread::sleep(Duration::from_millis(200));
        let s = self.next_seq();
        self.send(proto::dpi_payload(s, 18, current, d))
    }

    fn buttons_ok(&self) -> bool {
        self.detected.as_ref().map(|d| d.buttons_allowed()).unwrap_or(false)
    }

    fn set_buttons(&mut self, map: &[Code; 18]) -> Result<(), String> {
        if !self.buttons_ok() {
            return Err(BUTTONS_OFF.into());
        }
        // Safety net: left click must stay left click, and no rapid fire
        // except the factory's own button 10 setting.
        if map[proto::LEFT_CLICK_BUTTON] != proto::FACTORY_BUTTONS[proto::LEFT_CLICK_BUTTON] {
            return Err("Blocked: left click must stay left click.".into());
        }
        for (i, c) in map.iter().enumerate() {
            if proto::is_rapid_fire(c) && *c != proto::FACTORY_BUTTONS[i] {
                return Err(format!("Blocked: button {} is set to a rapid-fire action.", i + 1));
            }
        }
        let s1 = self.next_seq();
        let s2 = self.next_seq();
        let (p1, p2) = proto::button_payloads(s1, s2, map);
        self.send(p1)?;
        thread::sleep(Duration::from_millis(200));
        self.send(p2)
    }

    /// Read the status again after a write, a few times, until `exp` shows up.
    fn verify(&mut self, exp: &proto::Expect, before: Option<Status>, unverifiable: &str) -> Verify {
        let ack_note = if self.ack_seen { "" } else { " The mouse also gave no acknowledgement." };
        if exp.is_empty() {
            return Verify::Unconfirmed(format!("{unverifiable}{ack_note}"));
        }
        let mut last: Option<Status> = None;
        for _ in 0..5 {
            thread::sleep(Duration::from_millis(300));
            if let Ok(s) = self.read_status_raw() {
                if s.link == 0 {
                    return Verify::Unconfirmed(format!("The mouse looks asleep, so its answer can't be trusted. Move it and press Refresh.{ack_note}"));
                }
                let j = proto::judge(exp, before.as_ref(), &s);
                if !matches!(j, proto::Judgement::Differs(_)) {
                    return finish(j, unverifiable, ack_note);
                }
                last = Some(s);
            }
        }
        match last {
            Some(s) => match proto::judge(exp, before.as_ref(), &s) {
                proto::Judgement::Differs(m) => Verify::Mismatch(m),
                j => finish(j, unverifiable, ack_note),
            },
            None => Verify::Unconfirmed(format!("Couldn't read the status back to check.{ack_note}")),
        }
    }

    fn handle(&mut self, req: Request) -> Reply {
        if let Request::ReadStatus = req {
            let r = self.read_status();
            if r.is_err() {
                self.close();
            }
            return Reply::Status { detected: self.detected.clone(), unsupported: self.unsupported, result: r };
        }
        let (what, expect, unverifiable) = match &req {
            Request::SetLighting(l) => (
                "Lighting",
                proto::Expect { light_mode: Some(l.mode), ..Default::default() },
                if l.mode == proto::LIGHT_SOLID { "The color can't be read back." } else { "" },
            ),
            Request::SetDpiColors(_) => ("DPI colors", proto::Expect::default(), "The mouse can't report its DPI colors back."),
            Request::SetDpiValues(d, cur) => (
                "DPI values",
                proto::Expect { dpi_stage: Some((*cur).min(d.stages.clamp(1, 8) - 1)), ..Default::default() },
                "The mouse can't report its DPI values back (only which stage is active).",
            ),
            Request::SetButtons(_) => ("Buttons", proto::Expect::default(), "The mouse can't report its button map back."),
            Request::ApplyAll { .. } => (
                "All settings",
                proto::Expect { light_mode: None, dpi_stage: None, rate: None },
                "",
            ),
            Request::ReadStatus => unreachable!(),
        };
        let mut expect = expect;
        let mut unverifiable = unverifiable.to_string();
        if let Request::ApplyAll { lighting, dpi, .. } = &req {
            // Buttons are never written to an unconfirmed model, and never partially:
            // refuse the whole request before anything is sent.
            if !self.buttons_ok() {
                return Reply::Done { what: what.to_string(), result: Err(BUTTONS_OFF.into()) };
            }
            expect = proto::Expect { light_mode: Some(lighting.mode), dpi_stage: Some(0.min(dpi.stages.clamp(1, 8) - 1)), rate: None };
            unverifiable = "DPI values, DPI colors and buttons can't be read back.".into();
        }
        if let Request::SetButtons(_) = &req {
            if !self.buttons_ok() {
                return Reply::Done { what: what.to_string(), result: Err(BUTTONS_OFF.into()) };
            }
        }
        // status just before the write, so the readback can tell "changed" from "was already that"
        let before = if expect.is_empty() { None } else { self.read_status_raw().ok() };
        self.ack_seen = true;
        let res = match req {
            Request::SetLighting(l) => self.set_lighting(&l),
            Request::SetDpiColors(d) => self.set_dpi_colors(&d),
            Request::SetDpiValues(d, cur) => self.set_dpi_values(&d, cur),
            Request::SetButtons(m) => self.set_buttons(&m),
            Request::ApplyAll { lighting, dpi, buttons } => {
                let mut r = self.set_lighting(&lighting);
                if r.is_ok() {
                    thread::sleep(Duration::from_millis(200));
                    r = self.set_dpi_values(&dpi, 0);
                }
                if r.is_ok() {
                    thread::sleep(Duration::from_millis(200));
                    r = self.set_dpi_colors(&dpi);
                }
                if r.is_ok() {
                    thread::sleep(Duration::from_millis(200));
                    r = self.set_buttons(&buttons);
                }
                r
            }
            Request::ReadStatus => unreachable!(),
        };
        match res {
            Err(e) => {
                self.close();
                Reply::Done { what: what.to_string(), result: Err(e) }
            }
            Ok(()) => {
                let v = self.verify(&expect, before, &unverifiable);
                Reply::Done { what: what.to_string(), result: Ok(v) }
            }
        }
    }
}

/// Turn a judgement into the user-facing outcome. A match only counts as "confirmed"
/// when something really changed; `unverifiable` lists parts that can't be read back.
fn finish(j: proto::Judgement, unverifiable: &str, ack_note: &str) -> Verify {
    match j {
        proto::Judgement::Confirmed(what) => {
            if unverifiable.is_empty() || unverifiable.starts_with("The color") {
                let extra = if unverifiable.is_empty() { String::new() } else { format!(" {unverifiable}") };
                Verify::Confirmed(format!("The mouse now reports the new {what}.{extra}"))
            } else {
                Verify::Unconfirmed(format!("The mouse now reports the new {what}, but {}", lower_first(unverifiable)))
            }
        }
        proto::Judgement::Unproven(what) => Verify::Unconfirmed(format!(
            "The {what} already showed this before, so the readback can't prove the write. {unverifiable}{ack_note}"
        )),
        proto::Judgement::Differs(m) => Verify::Mismatch(m),
    }
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Read-only report for `--dump`: what the USB system shows for the supported IDs,
/// each interface's report list, and the result of the same safety gate and
/// status read the app uses. Writes nothing.
pub fn dump() -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "SM809 Control {} diagnostic (read-only)", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(out, "System: {} {}", std::env::consts::OS, std::env::consts::ARCH);
    let supported: Vec<String> = proto::SUPPORTED.iter().map(|(p, _)| format!("{:04X}:{:04X}", proto::VID, p)).collect();
    let _ = writeln!(out, "App supports: {}", supported.join(", "));
    let mut api = match HidApi::new() {
        Ok(a) => a,
        Err(e) => {
            let _ = writeln!(out, "HID system not available: {e}");
            return out;
        }
    };
    let _ = api.refresh_devices();
    let mut other: Vec<u16> = Vec::new();
    let mut n = 0;
    // One entry per device path (Linux lists a path once per usage page).
    let mut entries: Vec<(std::ffi::CString, EntryInfo)> = Vec::new();
    for d in api.device_list() {
        if d.vendor_id() != proto::VID {
            continue;
        }
        if !proto::SUPPORTED.iter().any(|(p, _)| *p == d.product_id()) {
            if !other.contains(&d.product_id()) {
                other.push(d.product_id());
            }
            continue;
        }
        let usage = (d.usage_page(), d.usage());
        if let Some((_, e)) = entries.iter_mut().find(|(p, _)| p.as_c_str() == d.path()) {
            if !e.usages.contains(&usage) {
                e.usages.push(usage);
            }
            continue;
        }
        entries.push((
            d.path().to_owned(),
            EntryInfo {
                pid: d.product_id(),
                product: d.product_string().unwrap_or("?").to_string(),
                manufacturer: d.manufacturer_string().unwrap_or("?").to_string(),
                bcd: d.release_number(),
                interface: d.interface_number(),
                usages: vec![usage],
            },
        ));
    }
    for (path, e) in &entries {
        n += 1;
        let _ = writeln!(out, "\n== Device {n} ==");
        let _ = writeln!(out, "ID: {:04X}:{:04X}", proto::VID, e.pid);
        let _ = writeln!(out, "USB product name: {}", e.product);
        let _ = writeln!(out, "USB manufacturer: {}", e.manufacturer);
        let _ = writeln!(out, "USB version (bcdDevice): 0x{:04X}", e.bcd);
        let _ = writeln!(out, "Interface: {}", e.interface);
        let usages: Vec<String> = e.usages.iter().map(|(p, u)| format!("0x{p:04X}/0x{u:04X}")).collect();
        let _ = writeln!(out, "Usage page/usage: {}", usages.join(", "));
        let _ = writeln!(out, "Path: {}", path.to_string_lossy());
        match api.open_path(path) {
            Ok(dev) => match read_descriptor(&dev) {
                Ok(desc) => {
                    let _ = writeln!(out, "Report descriptor ({} bytes):\n{}Reports:\n{}", desc.len(), gate::hex_dump(&desc), gate::summary(&desc));
                    // Raw reads of feature reports 5 and 6, only where this interface declares them.
                    // These are read requests (the same ones the app makes). Never 0xBC-0xBF.
                    let reports = gate::parse(&desc);
                    for id in [5u8, 6u8] {
                        if reports.iter().any(|r| r.kind == gate::Kind::Feature && r.id == id) {
                            let mut b = [0u8; proto::FEATURE_LEN];
                            b[0] = id;
                            match dev.get_feature_report(&mut b) {
                                Ok(len) => {
                                    let len = len.clamp(1, b.len());
                                    let _ = writeln!(out, "Raw read of feature report {id} ({len} bytes): {}", hex_line(&b[..len]));
                                }
                                Err(e) => {
                                    let _ = writeln!(out, "Raw read of feature report {id}: failed ({e})");
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    let _ = writeln!(out, "Report descriptor: {e}");
                }
            },
            Err(e) => {
                let _ = writeln!(out, "Could not open this interface to read its report list: {e}");
                if cfg!(target_os = "linux") {
                    let _ = writeln!(out, "(On Linux this usually means the udev rule is not installed yet. See the README.)");
                }
            }
        }
    }
    if n == 0 {
        let _ = writeln!(out, "\nNo supported dongle found.");
    }
    if !other.is_empty() {
        let ids: Vec<String> = other.iter().map(|p| format!("{:04X}:{:04X}", proto::VID, p)).collect();
        let _ = writeln!(out, "\nOther devices from the same maker, ignored by this app: {}", ids.join(", "));
    }
    let _ = writeln!(out, "\n== Safety gate and status read (read-only) ==");
    match check_status() {
        Ok((d, s)) => {
            let _ = writeln!(out, "Detected: {} ({}), {}", d.id_text(), d.product, if d.known { "tested dongle" } else { "passed the safety gate" });
            let _ = writeln!(out, "Status: OK {:?}", s);
            let _ = writeln!(out, "Sane values: {:?}", proto::status_is_sane(&s));
        }
        Err(e) => {
            let _ = writeln!(out, "Result: {e}");
        }
    }
    let _ = writeln!(out, "\nNothing was written to the mouse.");
    out
}

struct EntryInfo {
    pid: u16,
    product: String,
    manufacturer: String,
    bcd: u16,
    interface: i32,
    usages: Vec<(u16, u16)>,
}

fn hex_line(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{Code, FACTORY_BUTTONS};

    fn conn_for(pid: u16) -> Conn {
        let mut c = Conn::new();
        c.detected = Some(Detected { pid, product: "x".into(), known: pid == proto::PID_DONGLE, verified: true });
        c.unlocked = true;
        c
    }

    #[test]
    fn button_writes_are_refused_for_the_026f_before_anything_is_sent() {
        let mut c = conn_for(proto::PID_DONGLE_ALT);
        let map: [Code; 18] = FACTORY_BUTTONS;
        let e = c.set_buttons(&map).unwrap_err();
        assert!(e.contains("isn't confirmed"), "{e}");
        // nothing was opened or sent: the sequence counter never moved
        assert_eq!(c.seq, 30);
        assert!(c.feat.is_none());
    }

    #[test]
    fn factory_reset_and_profile_apply_are_refused_for_the_026f_as_a_whole() {
        let mut c = conn_for(proto::PID_DONGLE_ALT);
        let r = c.handle(Request::ApplyAll { lighting: Lighting::default(), dpi: Dpi::default(), buttons: Box::new(FACTORY_BUTTONS) });
        match r {
            Reply::Done { result: Err(e), .. } => assert!(e.contains("isn't confirmed"), "{e}"),
            _ => panic!("ApplyAll must be refused"),
        }
        assert_eq!(c.seq, 30);
        let r = c.handle(Request::SetButtons(Box::new(FACTORY_BUTTONS)));
        assert!(matches!(r, Reply::Done { result: Err(_), .. }));
    }

    #[test]
    fn the_tested_dongle_keeps_button_access() {
        let c = conn_for(proto::PID_DONGLE);
        assert!(c.buttons_ok());
        assert!(!conn_for(proto::PID_DONGLE_ALT).buttons_ok());
        assert!(!Conn::new().buttons_ok());
    }

    #[test]
    fn outcome_wording_only_says_confirmed_when_something_really_changed() {
        use proto::Judgement as J;
        assert!(matches!(finish(J::Confirmed("lighting effect".into()), "", ""), Verify::Confirmed(_)));
        assert!(matches!(finish(J::Confirmed("lighting effect".into()), "The color can't be read back.", ""), Verify::Confirmed(_)));
        assert!(matches!(finish(J::Confirmed("DPI stage".into()), "The mouse can't report its DPI values back.", ""), Verify::Unconfirmed(_)));
        assert!(matches!(finish(J::Unproven("lighting effect".into()), "", ""), Verify::Unconfirmed(_)));
        assert!(matches!(finish(J::Differs("x".into()), "", ""), Verify::Mismatch(_)));
    }
}
