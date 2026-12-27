//! Things that differ between Windows and Linux: starting at login and minimising windows.

use std::path::{Path, PathBuf};

/// The `Exec=` line of a Linux autostart file, quoted as the desktop entry rules require.
#[cfg_attr(windows, allow(dead_code))]
pub fn desktop_entry(exe: &str) -> String {
    let mut quoted = String::new();
    for c in exe.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
        if c == '%' {
            quoted.push('%');
        }
    }
    // The file format reads backslashes once more.
    let quoted = quoted.replace('\\', "\\\\");
    format!(
        "[Desktop Entry]\nType=Application\nName=HookEcho warnings\n\
         Comment=Watches for National Weather Service warnings\n\
         Exec=\"{quoted}\" --watch\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    )
}

#[cfg(windows)]
mod startup {
    use super::*;
    use crate::sound::quiet;
    const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

    pub fn enabled() -> bool {
        quiet("reg").args(["query", RUN, "/v", "HookEcho"]).output().is_ok_and(|o| o.status.success())
    }

    pub fn set(on: bool, exe: &Path) -> Result<(), String> {
        let mut command = quiet("reg");
        if on {
            let line = format!("\"{}\" --watch", exe.display());
            command.args(["add", RUN, "/v", "HookEcho", "/t", "REG_SZ", "/d", &line, "/f"]);
        } else if enabled() {
            command.args(["delete", RUN, "/v", "HookEcho", "/f"]);
        } else {
            return Ok(());
        }
        let out = command.output().map_err(|e| e.to_string())?;
        if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
    }
}

#[cfg(not(windows))]
mod startup {
    use super::*;

    fn file() -> PathBuf {
        dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("autostart/hookecho.desktop")
    }

    pub fn enabled() -> bool {
        file().exists()
    }

    pub fn set(on: bool, exe: &Path) -> Result<(), String> {
        let path = file();
        let done = if on {
            let exe = exe.to_str().ok_or("the program's folder has an unusual name")?;
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, desktop_entry(exe)))
        } else if path.exists() {
            std::fs::remove_file(&path)
        } else {
            Ok(())
        };
        done.map_err(|e| e.to_string())
    }
}

/// Is HookEcho set to start when the user logs in?
pub fn starts_at_login() -> bool {
    startup::enabled()
}

pub fn set_start_at_login(on: bool) -> Result<(), String> {
    let exe: PathBuf = std::env::current_exe().map_err(|e| e.to_string())?;
    startup::set(on, &exe)
}

/// Start the program again with another job, on its own.
pub fn start_self(job: &str) -> Result<std::process::Child, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = std::process::Command::new(exe);
    command.arg(job).stdin(std::process::Stdio::piped());
    command.spawn().map_err(|e| e.to_string())
}

/// Get other windows out of the way so the warning is seen.
#[cfg(windows)]
pub fn minimize_all() -> Result<(), String> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn FindWindowW(class: *const u16, title: *const u16) -> isize;
        fn SendMessageTimeoutW(window: isize, message: u32, w: usize, l: isize, flags: u32, ms: u32, result: *mut usize) -> isize;
    }
    let class: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
    const WM_COMMAND: u32 = 0x0111;
    const MINIMIZE_ALL: usize = 419;
    // SAFETY: `class` is NUL-terminated; the message carries no pointers.
    let sent = unsafe {
        let taskbar = FindWindowW(class.as_ptr(), std::ptr::null());
        let mut result = 0;
        taskbar != 0 && SendMessageTimeoutW(taskbar, WM_COMMAND, MINIMIZE_ALL, 0, 0x0002, 2000, &mut result) != 0
    };
    if sent { Ok(()) } else { Err("could not reach the Windows taskbar".into()) }
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn minimize_all() -> Result<(), String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask};

    const ICONIC: u32 = 3;
    let go = || -> Result<(), Box<dyn std::error::Error>> {
        let (connection, screen) = x11rb::connect(None)?;
        let root = connection.setup().roots[screen].root;
        let atom = |name: &str| -> Result<u32, Box<dyn std::error::Error>> {
            Ok(connection.intern_atom(false, name.as_bytes())?.reply()?.atom)
        };
        let (list, change, kind) = (atom("_NET_CLIENT_LIST")?, atom("WM_CHANGE_STATE")?, atom("_NET_WM_WINDOW_TYPE")?);
        let skip = [atom("_NET_WM_WINDOW_TYPE_DOCK")?, atom("_NET_WM_WINDOW_TYPE_DESKTOP")?];
        let state = atom("WM_STATE")?;
        // A window manager busy with one window can miss the next request, so look and ask again.
        for attempt in 0..4 {
            let windows = connection.get_property(false, root, list, AtomEnum::WINDOW, 0, 4096)?.reply()?;
            let mut asked = 0;
            for window in windows.value32().into_iter().flatten() {
                let types = connection.get_property(false, window, kind, AtomEnum::ATOM, 0, 16)?.reply();
                if types.is_ok_and(|t| t.value32().into_iter().flatten().any(|a| skip.contains(&a))) {
                    continue;
                }
                let now = connection.get_property(false, window, state, state, 0, 2)?.reply();
                if attempt > 0 && now.is_ok_and(|s| s.value32().and_then(|mut v| v.next()) == Some(ICONIC)) {
                    continue;
                }
                let message = ClientMessageEvent::new(32, window, change, [ICONIC, 0, 0, 0, 0]);
                let to = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
                connection.send_event(false, root, to, message)?;
                asked += 1;
            }
            connection.flush()?;
            if asked == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        Ok(())
    };
    let result = go().map_err(|e| format!("could not minimise windows: {e}"));
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return Err("this desktop (Wayland) does not let programs minimise other windows".into());
    }
    result
}

#[cfg(target_os = "macos")]
pub fn minimize_all() -> Result<(), String> {
    Err("minimising other windows is not supported on macOS".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_file_quotes_awkward_paths() {
        let text = desktop_entry("/home/a b/mini%scope$");
        assert!(text.contains(r#"Exec="/home/a b/mini%%scope\\$" --watch"#), "{text}");
    }
}
