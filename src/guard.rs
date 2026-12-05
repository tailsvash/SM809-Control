//! Looks for running games / anti-cheat so the app can refuse to write
//! settings while one is open. Read-only: it only reads process names
//! and, on Linux, each process's command line (so Proton/Wine games count).

/// Process names (lower case) that mean "a protected game is open".
/// Riot Vanguard's always-on service (vgc.exe) is not on this list because
/// it runs even when no game is open; League itself is.
pub const GAME_PROCESSES: &[(&str, &str)] = &[
    ("easyanticheat.exe", "Easy Anti-Cheat"),
    ("easyanticheat_eos.exe", "Easy Anti-Cheat"),
    ("eac_launcher.exe", "Easy Anti-Cheat"),
    ("beservice.exe", "BattlEye"),
    ("beservice_x64.exe", "BattlEye"),
    ("league of legends.exe", "League of Legends (Vanguard)"),
    ("valorant-win64-shipping.exe", "VALORANT (Vanguard)"),
];

const VANGUARD_PROCESSES: &[&str] = &["vgc.exe", "vgtray.exe"];

/// The last path component of a Windows or Unix path, lower-cased.
fn exe_file_name(raw: &str) -> String {
    raw.replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or(raw)
        .to_lowercase()
}

/// If this process name or command-line argument is a protected game, return
/// the label to show in the app.
pub fn game_label_for(raw: &str) -> Option<&'static str> {
    let file = exe_file_name(raw);
    GAME_PROCESSES
        .iter()
        .find(|(p, _)| *p == file)
        .map(|(_, label)| *label)
}

fn is_vanguard_name(raw: &str) -> bool {
    let file = exe_file_name(raw);
    VANGUARD_PROCESSES.iter().any(|p| *p == file)
}

/// Names of protected games/anti-cheat currently running.
pub fn running_games() -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for name in process_names() {
        if let Some(label) = game_label_for(&name) {
            if !found.iter().any(|f| f == label) {
                found.push(label.to_string());
            }
        }
    }
    found
}

#[cfg(windows)]
fn process_names() -> Vec<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut e) != 0 {
            loop {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                out.push(String::from_utf16_lossy(&e.szExeFile[..len]));
                if Process32NextW(snap, &mut e) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    out
}

#[cfg(not(windows))]
fn process_names() -> Vec<String> {
    // comm is only 15 characters, so "League of Legends.exe" would be cut off.
    // cmdline (and the exe symlink) still have the full Windows filename when
    // the game is running under Proton or Wine.
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return out;
    };
    for e in rd.flatten() {
        let path = e.path();
        let Some(pid) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if !pid.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Ok(s) = std::fs::read_to_string(path.join("comm")) {
            let t = s.trim();
            if !t.is_empty() {
                out.push(t.to_string());
            }
        }
        if let Ok(bytes) = std::fs::read(path.join("cmdline")) {
            for part in bytes.split(|b| *b == 0) {
                if part.is_empty() {
                    continue;
                }
                if let Ok(s) = std::str::from_utf8(part) {
                    out.push(s.to_string());
                }
            }
        }
        if let Ok(exe) = std::fs::read_link(path.join("exe")) {
            if let Some(s) = exe.to_str() {
                out.push(s.to_string());
            }
        }
    }
    out
}

/// True if Riot Vanguard is installed/running (scripts will stay off later).
pub fn vanguard_running() -> bool {
    process_names().iter().any(|n| is_vanguard_name(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_windows_style_names() {
        assert_eq!(game_label_for("EasyAntiCheat.exe"), Some("Easy Anti-Cheat"));
        assert_eq!(game_label_for("eac_launcher.exe"), Some("Easy Anti-Cheat"));
        assert_eq!(game_label_for("BEService.exe"), Some("BattlEye"));
        assert_eq!(game_label_for("League of Legends.exe"), Some("League of Legends (Vanguard)"));
        assert_eq!(game_label_for("VALORANT-Win64-Shipping.exe"), Some("VALORANT (Vanguard)"));
    }

    #[test]
    fn detects_proton_and_wine_paths() {
        assert_eq!(
            game_label_for(r"Z:\mnt\games\League of Legends\League of Legends.exe"),
            Some("League of Legends (Vanguard)")
        );
        assert_eq!(
            game_label_for("/home/user/.steam/steamapps/compatdata/123/pfx/drive_c/Riot Games/VALORANT/live/VALORANT-Win64-Shipping.exe"),
            Some("VALORANT (Vanguard)")
        );
        assert_eq!(
            game_label_for("/home/user/.local/share/Steam/steamapps/common/EasyAntiCheat/EasyAntiCheat.exe"),
            Some("Easy Anti-Cheat")
        );
        assert_eq!(
            game_label_for(r"C:\Program Files (x86)\Common Files\BattlEye\BEService_x64.exe"),
            Some("BattlEye")
        );
    }

    #[test]
    fn ignores_unrelated_processes() {
        assert_eq!(game_label_for("firefox"), None);
        assert_eq!(game_label_for("wine"), None);
        assert_eq!(game_label_for("steam"), None);
        // Vanguard's always-on service is not treated as "a game is open"
        assert_eq!(game_label_for("vgc.exe"), None);
        assert_eq!(game_label_for("vgtray.exe"), None);
    }

    #[test]
    fn vanguard_service_is_recognized() {
        assert!(is_vanguard_name("vgc.exe"));
        assert!(is_vanguard_name(r"C:\Program Files\Riot Vanguard\vgtray.exe"));
        assert!(!is_vanguard_name("explorer.exe"));
    }
}
