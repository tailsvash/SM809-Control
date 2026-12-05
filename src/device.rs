//! Talks to the mouse on a worker thread so the window never freezes.
//! Only ever opens devices with VID 04F3 / PID 809F (the SM809 2.4G dongle).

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

pub enum Reply {
    Status(Result<Status, String>),
    Done { what: String, result: Result<(), String> },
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
pub fn check_status() -> Result<Status, String> {
    Conn::new().read_status()
}

struct Conn {
    api: Option<HidApi>,
    /// feature collection (COL05 on Windows)
    feat: Option<HidDevice>,
    /// input collection (COL04 on Windows); on Linux the same node as feat
    input: Option<HidDevice>,
    seq: u8,
}

impl Conn {
    fn new() -> Self {
        Self { api: None, feat: None, input: None, seq: 30 }
    }

    fn next_seq(&mut self) -> u8 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    fn open(&mut self) -> Result<(), String> {
        if self.feat.is_some() {
            return Ok(());
        }
        if self.api.is_none() {
            self.api = Some(HidApi::new().map_err(|e| format!("HID system not available: {e}"))?);
        }
        let api = self.api.as_mut().unwrap();
        api.refresh_devices().map_err(|e| format!("Could not list USB devices: {e}"))?;
        let mut feat_path = None;
        let mut input_path = None;
        let mut fallback = None;
        for d in api.device_list() {
            // Hard lock: this app talks to the SM809 dongle and nothing else.
            if d.vendor_id() != proto::VID || d.product_id() != proto::PID_DONGLE {
                continue;
            }
            if d.interface_number() != 1 {
                continue;
            }
            let path = d.path().to_string_lossy().to_lowercase();
            if path.contains("col05") {
                feat_path = Some(d.path().to_owned());
            } else if path.contains("col04") {
                input_path = Some(d.path().to_owned());
            } else if !path.contains("col0") {
                // Linux hidraw: one node carries every collection
                fallback = Some(d.path().to_owned());
            }
        }
        let (fp, ip) = match (feat_path, input_path, fallback) {
            (Some(f), Some(i), _) => (f, i),
            (_, _, Some(f)) => (f.clone(), f),
            _ => {
                return Err("SM809 not found. Is the 2.4G dongle plugged in and the mouse switched to 2.4G?".into());
            }
        };
        let feat = api.open_path(&fp).map_err(|e| format!("Could not open the mouse settings channel: {e}"))?;
        let input = if ip == fp {
            api.open_path(&ip).map_err(|e| format!("Could not open the mouse status channel: {e}"))?
        } else {
            api.open_path(&ip).map_err(|e| format!("Could not open the mouse status channel: {e}"))?
        };
        self.feat = Some(feat);
        self.input = Some(input);
        Ok(())
    }

    fn close(&mut self) {
        self.feat = None;
        self.input = None;
    }

    fn read_status(&mut self) -> Result<Status, String> {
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

    /// Send one command and wait for the "got it" answer, up to 3 tries.
    fn send(&mut self, payload: Vec<u8>) -> Result<(), String> {
        self.open()?;
        let report = proto::build_report(&payload);
        let feat = self.feat.as_ref().unwrap();
        let mut last_err = String::from("The mouse did not confirm the change.");
        for attempt in 0..3u64 {
            if attempt > 0 {
                thread::sleep(Duration::from_millis(100 + attempt * 50));
            }
            if let Err(e) = feat.send_feature_report(&report) {
                last_err = format!("Sending failed: {e}");
                continue;
            }
            thread::sleep(Duration::from_millis(60));
            let mut ack = [0u8; proto::FEATURE_LEN];
            ack[0] = 6;
            match feat.get_feature_report(&mut ack) {
                Ok(_) if ack[1] == 1 => return Ok(()),
                Ok(_) => last_err = "The mouse said the change failed.".into(),
                Err(e) => last_err = format!("No answer from the mouse: {e}"),
            }
        }
        Err(last_err)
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

    fn set_buttons(&mut self, map: &[Code; 18]) -> Result<(), String> {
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

    fn handle(&mut self, req: Request) -> Reply {
        let out = match req {
            Request::ReadStatus => {
                let r = self.read_status();
                if r.is_err() {
                    self.close();
                }
                return Reply::Status(r);
            }
            Request::SetLighting(l) => ("Lighting", self.set_lighting(&l)),
            Request::SetDpiColors(d) => ("DPI colors", self.set_dpi_colors(&d)),
            Request::SetDpiValues(d, cur) => ("DPI values", self.set_dpi_values(&d, cur)),
            Request::SetButtons(m) => ("Buttons", self.set_buttons(&m)),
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
                ("All settings", r)
            }
        };
        if out.1.is_err() {
            self.close();
        }
        Reply::Done { what: out.0.to_string(), result: out.1 }
    }
}
