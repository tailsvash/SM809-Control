// No console window on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod bg;
mod device;
mod gate;
mod guard;
mod proto;
mod store;

fn icon() -> eframe::egui::IconData {
    let img = image::load_from_memory(include_bytes!("../assets/icon-256.png"))
        .map(|i| i.to_rgba8())
        .unwrap_or_else(|_| image::RgbaImage::new(1, 1));
    eframe::egui::IconData { width: img.width(), height: img.height(), rgba: img.into_raw() }
}

fn main() -> eframe::Result {
    // Read-only health check: `sm809-control.exe --check [result.txt]`.
    // Asks the mouse for its status (never writes a setting) and exits.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|a| a == "--check").unwrap_or(false) {
        let text = match device::check_status() {
            Ok((d, s)) => format!("OK {} {:?}\n", d.id_text(), s),
            Err(e) => format!("ERROR {e}\n"),
        };
        print!("{text}");
        if let Some(out) = args.get(2) {
            let _ = std::fs::write(out, &text);
        }
        return Ok(());
    }
    // Read-only diagnostic: `sm809-control --dump [file]`. On Windows the app has no
    // console window, so without a file name it saves SM809-dump.txt in the current folder.
    if args.get(1).map(|a| a == "--dump").unwrap_or(false) {
        let text = device::dump();
        let out = args.get(2).cloned().or_else(|| if cfg!(windows) { Some("SM809-dump.txt".to_string()) } else { None });
        print!("{text}");
        if let Some(path) = out {
            let _ = std::fs::write(path, &text);
        }
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("SM809 Control")
            .with_inner_size([1000.0, 700.0])
            .with_min_inner_size([860.0, 580.0])
            .with_icon(std::sync::Arc::new(icon())),
        ..Default::default()
    };
    eframe::run_native("SM809 Control", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
