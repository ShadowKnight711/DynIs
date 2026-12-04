//! DynIs opens .torrent files and magnet: links (Settings → Downloads, on by
//! default since 2.5.0). Per user (HKCU), no admin. Turning it off
//! removes only what DynIs wrote. Windows may still ask which app to use the
//! first time, which is the user's choice to make.

/// The command line Windows runs: `"DynIs.exe" --dl-open "%1"`.
pub fn open_command(exe: &str) -> String {
    format!("\"{exe}\" --dl-open \"%1\"")
}

#[cfg(windows)]
fn reg(args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("reg")
        .args(args)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(windows)]
fn reg_query_default(key: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("reg")
        .args(["query", key, "/ve"])
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    text.lines()
        .find(|l| l.contains("REG_SZ"))
        .and_then(|l| l.split("REG_SZ").nth(1))
        .map(|v| v.trim().to_string())
}

#[cfg(windows)]
pub fn set(on: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.to_string_lossy().to_string();
    let cmd = open_command(&exe);
    let classes = r"HKCU\Software\Classes";
    let prog = format!(r"{classes}\DynIs.Torrent");
    let magnet = format!(r"{classes}\magnet");
    if on {
        let ok = reg(&["add", &prog, "/ve", "/d", "Torrent file", "/f"])
            && reg(&["add", &format!(r"{prog}\DefaultIcon"), "/ve", "/d", &format!("\"{exe}\",0"), "/f"])
            && reg(&["add", &format!(r"{prog}\shell\open\command"), "/ve", "/d", &cmd, "/f"])
            && reg(&["add", &format!(r"{classes}\.torrent\OpenWithProgids"), "/v", "DynIs.Torrent", "/d", "", "/f"])
            && reg(&["add", &format!(r"{classes}\.torrent"), "/ve", "/d", "DynIs.Torrent", "/f"])
            && reg(&["add", &magnet, "/ve", "/d", "URL:Magnet link", "/f"])
            && reg(&["add", &magnet, "/v", "URL Protocol", "/d", "", "/f"])
            && reg(&["add", &format!(r"{magnet}\shell\open\command"), "/ve", "/d", &cmd, "/f"]);
        notify();
        return if ok { Ok(()) } else { Err("Windows didn't accept the file types.".into()) };
    }
    let _ = reg(&["delete", &prog, "/f"]);
    let _ = reg(&["delete", &format!(r"{classes}\.torrent\OpenWithProgids"), "/v", "DynIs.Torrent", "/f"]);
    if reg_query_default(&format!(r"{classes}\.torrent")).as_deref() == Some("DynIs.Torrent") {
        let _ = reg(&["delete", &format!(r"{classes}\.torrent"), "/ve", "/f"]);
    }
    // The magnet handler only if it is ours.
    if reg_query_default(&format!(r"{magnet}\shell\open\command")).is_some_and(|c| c.contains("--dl-open")) {
        let _ = reg(&["delete", &magnet, "/f"]);
    }
    notify();
    Ok(())
}

#[cfg(windows)]
fn notify() {
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// At startup, while the setting is on: registers DynIs as the opener unless
/// Windows already sends magnet links to this DynIs (no registry writes then).
#[cfg(windows)]
pub fn ensure() {
    let Ok(exe) = std::env::current_exe() else { return };
    let cmd = open_command(&exe.to_string_lossy());
    let ours = |key: &str| reg_query_default(key).is_some_and(|c| c.eq_ignore_ascii_case(&cmd));
    if ours(r"HKCU\Software\Classes\magnet\shell\open\command")
        && ours(r"HKCU\Software\Classes\DynIs.Torrent\shell\open\command")
        && reg_query_default(r"HKCU\Software\Classes\.torrent").as_deref() == Some("DynIs.Torrent")
    {
        return;
    }
    let _ = set(true);
}

#[cfg(not(windows))]
pub fn ensure() {}

#[cfg(not(windows))]
pub fn set(_on: bool) -> Result<(), String> {
    Err("Opening torrents from files and links is Windows-only for now.".into())
}

/// Settings → Downloads → "Open .torrent files and magnet links".
#[tauri::command]
pub fn dl_set_torrent_handler(on: bool) -> Result<(), String> {
    set(on)
}

/// `DynIs.exe --dl-open <magnet or .torrent>`: hands it to the running
/// DynIs through the download inbox (or the one about to start).
pub fn hand_over(arg: &str) -> bool {
    let arg = arg.trim().trim_matches('"');
    let mut req = super::inbox::Request {
        req_id: format!("open{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)),
        force: true,
        ..Default::default()
    };
    if super::torrent::is_magnet(arg) {
        req.url = arg.to_string();
    } else if arg.to_lowercase().ends_with(".torrent") && std::path::Path::new(arg).is_absolute() {
        req.torrent_file = Some(arg.to_string());
    } else {
        return false;
    }
    super::inbox::submit(&req)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_open_command_quotes_everything() {
        assert_eq!(super::open_command(r"C:\Program Files\DynIs\DynIs.exe"), r#""C:\Program Files\DynIs\DynIs.exe" --dl-open "%1""#);
    }
}
