//! Opt-in OS registration of the `melee://` handler (`melee --register-links` / `--unregister-links`). Nothing
//! registers on its own.
//!
//! * Linux: `$XDG_DATA_HOME/applications/melee-links.desktop` (default `~/.local/share`) with
//!   `MimeType=x-scheme-handler/melee;` and `Exec="<exe>" --link %u`, then `xdg-mime default melee-links.desktop
//!   x-scheme-handler/melee` (which writes `$XDG_CONFIG_HOME/mimeapps.list`); without xdg-mime the mimeapps.list line is
//!   written here. Unregistering removes the file and the mimeapps.list default when it names this file.
//! * Windows: `HKCU\Software\Classes\melee` (`URL Protocol`, `shell\open\command` = `"<exe>" --link "%1"`).
//!   Unregistering deletes the key.
//!
//! The desktop / browser hands the link over as ONE argument (`%u` / `"%1"`), and `melee --link` takes exactly one.
use std::path::{Path, PathBuf};

pub const DESKTOP_FILE: &str = "melee-links.desktop";
pub const MIME: &str = "x-scheme-handler/melee";

/// The `.desktop` entry for `exe`. Refuses an exe path the Exec quoting cannot carry plainly.
pub fn desktop_entry(exe: &Path) -> Result<String, String> {
    let e = exe.to_str().ok_or("the executable path is not UTF-8")?;
    if !exe.is_absolute() || e.chars().any(|c| c.is_control() || matches!(c, '"' | '`' | '$' | '\\' | '%')) {
        return Err(format!("cannot register this executable path (needs an absolute path without \" ` $ \\ %): {e}"));
    }
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName=Melee (melee:// links)\nComment=Opens melee:// links in the game\nExec=\"{e}\" --link %u\nTerminal=false\nNoDisplay=true\nMimeType={MIME};\nCategories=Game;\n"
    ))
}

/// `$XDG_DATA_HOME` (absolute) or `$HOME/.local/share`.
pub fn data_home() -> Option<PathBuf> {
    xdg("XDG_DATA_HOME", ".local/share")
}

/// `$XDG_CONFIG_HOME` (absolute) or `$HOME/.config`.
pub fn config_home() -> Option<PathBuf> {
    xdg("XDG_CONFIG_HOME", ".config")
}

fn xdg(var: &str, under_home: &str) -> Option<PathBuf> {
    match std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(p) => Some(p),
        None => std::env::var_os("HOME").map(|h| PathBuf::from(h).join(under_home)),
    }
}

/// mimeapps.list with `x-scheme-handler/melee=<file>;` set in `[Default Applications]` (other lines kept).
pub fn mimeapps_set(text: &str, file: &str) -> String {
    edit_default(text, Some(file))
}

/// mimeapps.list without the melee default, when it names `file` (another handler's line is kept).
pub fn mimeapps_unset(text: &str, file: &str) -> String {
    let mut out = String::new();
    let mut in_default = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_default = t == "[Default Applications]";
        }
        if in_default {
            if let Some(v) = t.strip_prefix(MIME).and_then(|r| r.trim_start().strip_prefix('=')) {
                let rest: Vec<&str> = v.split(';').map(str::trim).filter(|x| !x.is_empty() && *x != file).collect();
                if !rest.is_empty() {
                    out.push_str(&format!("{MIME}={};\n", rest.join(";")));
                }
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn edit_default(text: &str, file: Option<&str>) -> String {
    let mut out = String::new();
    let mut in_default = false;
    let mut done = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if in_default && !done {
                if let Some(f) = file {
                    out.push_str(&format!("{MIME}={f};\n"));
                }
                done = true;
            }
            in_default = t == "[Default Applications]";
        }
        if in_default && t.strip_prefix(MIME).is_some_and(|r| r.trim_start().starts_with('=')) {
            continue; // replaced below
        }
        out.push_str(line);
        out.push('\n');
    }
    if !done {
        if !in_default {
            if !out.is_empty() && !out.ends_with("\n\n") {
                out.push('\n');
            }
            out.push_str("[Default Applications]\n");
        }
        if let Some(f) = file {
            out.push_str(&format!("{MIME}={f};\n"));
        }
    }
    out
}

/// Register on Linux: write the .desktop file into `data/applications`, make it the default for melee:// (xdg-mime
/// when `xdg_mime` is true and it runs, else mimeapps.list in `config` directly). Returns what was done, line by line.
pub fn register_linux(exe: &Path, data: &Path, config: &Path, xdg_mime: bool) -> Result<Vec<String>, String> {
    let entry = desktop_entry(exe)?;
    let apps = data.join("applications");
    std::fs::create_dir_all(&apps).map_err(|e| format!("{}: {e}", apps.display()))?;
    let f = apps.join(DESKTOP_FILE);
    std::fs::write(&f, entry).map_err(|e| format!("{}: {e}", f.display()))?;
    let mut notes = vec![format!("wrote {}", f.display())];
    // xdg-mime writes mimeapps.list there but does not make the folder
    std::fs::create_dir_all(config).map_err(|e| format!("{}: {e}", config.display()))?;
    let ran = xdg_mime
        && std::process::Command::new("xdg-mime")
            .args(["default", DESKTOP_FILE, MIME])
            .env("XDG_DATA_HOME", data)
            .env("XDG_CONFIG_HOME", config)
            .stdin(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    let list = config.join("mimeapps.list");
    let has_default = std::fs::read_to_string(&list).is_ok_and(|t| mimeapps_unset(&t, DESKTOP_FILE) != t);
    if ran && has_default {
        notes.push(format!("xdg-mime default {DESKTOP_FILE} {MIME}"));
    } else {
        let old = std::fs::read_to_string(&list).unwrap_or_default();
        std::fs::write(&list, mimeapps_set(&old, DESKTOP_FILE)).map_err(|e| format!("{}: {e}", list.display()))?;
        notes.push(format!("set {MIME} in {}", list.display()));
    }
    Ok(notes)
}

/// Undo [`register_linux`]: remove the .desktop file, and the mimeapps.list default when it names it.
pub fn unregister_linux(data: &Path, config: &Path) -> Result<Vec<String>, String> {
    let mut notes = Vec::new();
    let f = data.join("applications").join(DESKTOP_FILE);
    match std::fs::remove_file(&f) {
        Ok(()) => notes.push(format!("removed {}", f.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => notes.push(format!("{} was not there", f.display())),
        Err(e) => return Err(format!("{}: {e}", f.display())),
    }
    let list = config.join("mimeapps.list");
    if let Ok(t) = std::fs::read_to_string(&list) {
        let n = mimeapps_unset(&t, DESKTOP_FILE);
        if n != t {
            std::fs::write(&list, n).map_err(|e| format!("{}: {e}", list.display()))?;
            notes.push(format!("removed the {MIME} default from {}", list.display()));
        }
    }
    Ok(notes)
}

/// Whether melee:// is registered on Linux (the settings row's state): the .desktop file is there and mimeapps.list
/// makes it the default.
pub fn is_registered_linux(data: &Path, config: &Path) -> bool {
    data.join("applications").join(DESKTOP_FILE).is_file()
        && std::fs::read_to_string(config.join("mimeapps.list")).is_ok_and(|t| mimeapps_unset(&t, DESKTOP_FILE) != t)
}

/// Whether `HKCU\Software\Classes\melee\shell\open\command` exists. (Written for the desktop to test; not built on
/// Linux.)
#[cfg(windows)]
pub fn is_registered_windows() -> bool {
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ};
    let path: Vec<u16> = r"Software\Classes\melee\shell\open\command".encode_utf16().chain([0]).collect();
    let mut k: HKEY = std::ptr::null_mut();
    let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut k) };
    if r == 0 {
        unsafe { RegCloseKey(k) };
    }
    r == 0
}

/// The Windows `shell\open\command` value for `exe`.
pub fn windows_command(exe: &str) -> String {
    format!("\"{exe}\" --link \"%1\"")
}

/// Register on Windows: `HKCU\Software\Classes\melee`. (Written for the desktop to test; not built on Linux.)
#[cfg(windows)]
pub fn register_windows(exe: &Path) -> Result<Vec<String>, String> {
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ};
    let e = exe.to_str().ok_or("the executable path is not UTF-8")?;
    if e.contains('"') {
        return Err("the executable path has a quote".into());
    }
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let set = |sub: &str, name: Option<&str>, value: &str| -> Result<(), String> {
        let mut k: HKEY = std::ptr::null_mut();
        let path = w(&format!(r"Software\Classes\melee{sub}"));
        let r = unsafe { RegCreateKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, std::ptr::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, std::ptr::null(), &mut k, std::ptr::null_mut()) };
        if r != 0 {
            return Err(format!(r"HKCU\Software\Classes\melee{sub}: error {r}"));
        }
        let v = w(value);
        let n = name.map(w);
        let r = unsafe { RegSetValueExW(k, n.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()), 0, REG_SZ, v.as_ptr() as *const u8, (v.len() * 2) as u32) };
        unsafe { RegCloseKey(k) };
        if r != 0 {
            return Err(format!(r"HKCU\Software\Classes\melee{sub}: set value: error {r}"));
        }
        Ok(())
    };
    set("", None, "URL:Melee link")?;
    set("", Some("URL Protocol"), "")?;
    set(r"\DefaultIcon", None, &format!("\"{e}\",0"))?;
    let cmd = windows_command(e);
    set(r"\shell\open\command", None, &cmd)?;
    Ok(vec![format!(r"HKCU\Software\Classes\melee\shell\open\command = {cmd}")])
}

/// Unregister on Windows: delete `HKCU\Software\Classes\melee`.
#[cfg(windows)]
pub fn unregister_windows() -> Result<Vec<String>, String> {
    use windows_sys::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};
    let path: Vec<u16> = r"Software\Classes\melee".encode_utf16().chain([0]).collect();
    let r = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, path.as_ptr()) };
    // ERROR_FILE_NOT_FOUND (2): it was not registered
    match r {
        0 => Ok(vec![r"deleted HKCU\Software\Classes\melee".into()]),
        2 => Ok(vec![r"HKCU\Software\Classes\melee was not there".into()]),
        e => Err(format!(r"HKCU\Software\Classes\melee: error {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entry_quotes_and_refuses() {
        let t = desktop_entry(Path::new("/opt/my melee/melee")).unwrap();
        assert!(t.contains("Exec=\"/opt/my melee/melee\" --link %u\n"));
        assert!(t.contains("MimeType=x-scheme-handler/melee;\n"));
        assert!(t.contains("NoDisplay=true"));
        for bad in ["relative/melee", "/a\"b/melee", "/a$b", "/a`b", "/a\\b", "/a%u", "/a\nb"] {
            assert!(desktop_entry(Path::new(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn mimeapps_edits() {
        assert_eq!(mimeapps_set("", DESKTOP_FILE), "[Default Applications]\nx-scheme-handler/melee=melee-links.desktop;\n");
        let t = "[Added Associations]\ntext/plain=a.desktop;\n\n[Default Applications]\ntext/html=firefox.desktop;\nx-scheme-handler/melee=old.desktop;\n\n[Removed Associations]\n";
        let s = mimeapps_set(t, DESKTOP_FILE);
        assert!(s.contains("text/html=firefox.desktop;\n"));
        assert!(s.contains("x-scheme-handler/melee=melee-links.desktop;\n"));
        assert!(!s.contains("old.desktop"));
        assert!(s.contains("[Removed Associations]"));
        assert_eq!(s.matches("x-scheme-handler/melee").count(), 1);
        // unset removes only our handler
        let u = mimeapps_unset(&s, DESKTOP_FILE);
        assert!(!u.contains("x-scheme-handler/melee"));
        assert!(u.contains("text/html=firefox.desktop;"));
        let other = "[Default Applications]\nx-scheme-handler/melee=other.desktop;\n";
        assert_eq!(mimeapps_unset(other, DESKTOP_FILE), other);
        // no [Default Applications] section yet
        let s = mimeapps_set("[Added Associations]\na=b;\n", DESKTOP_FILE);
        assert!(s.ends_with("[Default Applications]\nx-scheme-handler/melee=melee-links.desktop;\n"), "{s}");
    }

    #[test]
    fn register_and_unregister_in_a_temp_home() {
        let d = std::env::temp_dir().join(format!("melee-links-reg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (data, config) = (d.join("data"), d.join("config"));
        // without xdg-mime: the mimeapps.list line is written here
        assert!(!is_registered_linux(&data, &config));
        let n = register_linux(Path::new("/opt/melee/melee"), &data, &config, false).unwrap();
        assert_eq!(n.len(), 2, "{n:?}");
        assert!(is_registered_linux(&data, &config));
        assert!(data.join("applications").join(DESKTOP_FILE).is_file());
        let list = std::fs::read_to_string(config.join("mimeapps.list")).unwrap();
        assert!(list.contains("x-scheme-handler/melee=melee-links.desktop;"));
        unregister_linux(&data, &config).unwrap();
        assert!(!data.join("applications").join(DESKTOP_FILE).exists());
        assert!(!std::fs::read_to_string(config.join("mimeapps.list")).unwrap().contains("melee"));
        assert!(!is_registered_linux(&data, &config));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn windows_command_line() {
        assert_eq!(windows_command(r"C:\Games\Melee\melee.exe"), r#""C:\Games\Melee\melee.exe" --link "%1""#);
    }
}
