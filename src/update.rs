//! New versions of Ledge from its GitHub releases. Found by itself, installed only when asked.

use crate::{emit, on_main, signed};
use serde::Deserialize;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

const RELEASES: &str = "https://github.com/Goodmancov2/Ledge/releases";
const HERE: &str = env!("CARGO_PKG_VERSION");
const TOO_BIG: u64 = 100 << 20;

/// Read by the background check; follows the setting.
pub static DAILY: AtomicBool = AtomicBool::new(true);
static BUSY: AtomicBool = AtomicBool::new(false);
static FOUND: Mutex<Option<New>> = Mutex::new(None);

#[derive(Deserialize, Clone, Debug, PartialEq)]
struct New {
    version: String,
    size: u64,
    sha256: String,
    #[serde(default)]
    notes: String,
}

fn here() -> String {
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("LEDGE_AS") {
        return v;
    }
    HERE.into()
}

pub fn start() {
    say("idle", None, "");
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(20));
        loop {
            if DAILY.load(Ordering::Relaxed) {
                look(false);
            }
            std::thread::sleep(Duration::from_secs(24 * 3600));
        }
    });
}

fn say(state: &str, new: Option<&New>, error: &str) {
    let v = json!({"state": state, "here": here(), "version": new.map(|n| &n.version), "notes": new.map(|n| &n.notes), "error": error});
    on_main(move || emit("update", &v));
}

/// Looks for a newer version. A check nobody asked for says nothing when it fails.
pub fn look(asked: bool) {
    if BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    if asked {
        say("looking", None, "");
    }
    match newest(&format!("{RELEASES}/latest/download"), &here()) {
        Ok(Some(n)) => {
            say("found", Some(&n), "");
            *FOUND.lock().unwrap() = Some(n);
        }
        Ok(None) if asked => say("current", None, ""),
        Err(e) if asked => say("failed", None, &e),
        _ => {}
    }
    BUSY.store(false, Ordering::Relaxed);
}

pub fn install() {
    let Some(new) = FOUND.lock().unwrap().clone() else { return };
    if BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    say("fetching", Some(&new), "");
    let done = app().and_then(|app| {
        put(&new, &format!("{RELEASES}/download/v{}", new.version), &app)?;
        Ok(app)
    });
    BUSY.store(false, Ordering::Relaxed);
    match done {
        Err(e) => say("failed", Some(&new), &e),
        Ok(app) => {
            // Waits for this copy to end, then opens the new one.
            let wait = "while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open \"$2\"";
            let r = Command::new("/bin/sh").args(["-c", wait, "sh", &std::process::id().to_string()]).arg(&app).spawn();
            match r {
                Ok(_) => on_main(crate::quit),
                Err(_) => say("failed", None, "The new version is in place. Quit and open Ledge to use it."),
            }
        }
    }
}

/// The app bundle this copy runs from.
fn app() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let app = exe.ancestors().nth(3).filter(|p| p.extension().is_some_and(|e| e == "app"));
    // macOS runs a freshly downloaded app from a hidden read-only copy until it is moved.
    match app {
        Some(p) if !p.components().any(|c| c.as_os_str() == "AppTranslocation" || c.as_os_str() == "Volumes") => Ok(p.into()),
        _ => Err("Move Ledge to your Applications folder first, then open it from there.".into()),
    }
}

fn newest(from: &str, here: &str) -> Result<Option<New>, String> {
    let body = signed::fetch(&format!("{from}/update.json"), 1 << 16)?;
    let sig = signed::fetch(&format!("{from}/update.json.sig"), 1 << 10)?;
    signed::check("ledge update", &body, &sig)?;
    read(&body, here)
}

fn read(body: &[u8], here: &str) -> Result<Option<New>, String> {
    let n: New = serde_json::from_slice(body).map_err(|_| "GitHub's answer couldn't be read. Try again later.")?;
    let v = signed::version(&n.version).ok_or("The new version has an unknown number.")?;
    if n.size > TOO_BIG {
        return Err("The new version is bigger than expected.".into());
    }
    // An old release can't be passed off as an update.
    Ok((Some(v) > signed::version(here)).then_some(n))
}

/// Fetches the new app, checks it is exactly what was signed, and only then swaps it in.
fn put(new: &New, from: &str, app: &Path) -> Result<(), String> {
    let zip = signed::fetch(&format!("{from}/ledge_v{}.zip", new.version), new.size)?;
    if zip.len() as u64 != new.size || signed::sha256(&zip) != new.sha256 {
        return Err("The download doesn't match the signed version. Nothing was changed.".into());
    }
    let beside = app.parent().ok_or("Ledge can't find its own folder.")?;
    let room = beside.join(format!(".ledge-update-{}", std::process::id()));
    let _ = fs::remove_dir_all(&room);
    fs::create_dir(&room).map_err(|_| "Ledge can't replace itself here. Move it to your Applications folder first.")?;
    let r = swap(new, &zip, &room, app);
    let _ = fs::remove_dir_all(&room);
    r
}

fn swap(new: &New, zip: &[u8], room: &Path, app: &Path) -> Result<(), String> {
    let (file, out, old) = (room.join("new.zip"), room.join("new"), room.join("old.app"));
    fs::write(&file, zip).map_err(|e| format!("{e}. Nothing was changed."))?;
    let ok = |c: &mut Command| c.output().is_ok_and(|o| o.status.success());
    let next = out.join("Ledge.app");
    let says = |key: &str| {
        let o = Command::new("/usr/bin/plutil").args(["-extract", key, "raw"]).arg(next.join("Contents/Info.plist")).output();
        o.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
    };
    if !ok(Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(&file).arg(&out))
        || says("CFBundleIdentifier") != "local.ledge.dock"
        || says("CFBundleShortVersionString") != new.version
        || !ok(Command::new("/usr/bin/codesign").args(["--verify", "--strict"]).arg(&next))
    {
        return Err("The download isn't a working copy of Ledge. Nothing was changed.".into());
    }
    fs::rename(app, &old).map_err(|_| "Ledge can't replace itself here. Nothing was changed.")?;
    fs::rename(&next, app).map_err(|_| {
        let _ = fs::rename(&old, app);
        "The new version couldn't be put in place. Nothing was changed.".to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(at: &Path, version: &str) {
        fs::create_dir_all(at.join("Contents/MacOS")).unwrap();
        fs::copy("/usr/bin/true", at.join("Contents/MacOS/ledge")).unwrap();
        fs::write(at.join("Contents/Info.plist"), format!("<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>local.ledge.dock</string><key>CFBundleExecutable</key><string>ledge</string><key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>")).unwrap();
        assert!(Command::new("/usr/bin/codesign").args(["--force", "-s", "-"]).arg(at).output().unwrap().status.success());
    }

    fn version_at(app: &Path) -> bool {
        fs::read_to_string(app.join("Contents/Info.plist")).unwrap().contains("9.0.0")
    }

    #[test]
    fn swaps_in_only_what_was_signed() {
        let dir = std::env::temp_dir().join(format!("ledge-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (app, src) = (dir.join("home/Ledge.app"), dir.join("src/Ledge.app"));
        bundle(&app, "1.0.0");
        bundle(&src, "9.0.0");
        let zip = dir.join("ledge_v9.0.0.zip");
        assert!(Command::new("/usr/bin/ditto").args(["-c", "-k", "--keepParent"]).arg(&src).arg(&zip).status().unwrap().success());
        let good = fs::read(&zip).unwrap();
        let new = New { version: "9.0.0".into(), size: good.len() as u64, sha256: signed::sha256(&good), notes: String::new() };
        let from = format!("file://{}", dir.display());

        // One changed byte, a longer file, and a zip whose app says another version.
        let mut bad = good.clone();
        bad[good.len() / 2] ^= 1;
        fs::write(&zip, &bad).unwrap();
        assert!(put(&new, &from, &app).unwrap_err().contains("match"));
        fs::write(&zip, [&good[..], b"x"].concat()).unwrap();
        assert!(put(&new, &from, &app).is_err());
        fs::write(&zip, &good).unwrap();
        fs::copy(&zip, dir.join("ledge_v9.0.1.zip")).unwrap();
        assert!(put(&New { version: "9.0.1".into(), ..new.clone() }, &from, &app).unwrap_err().contains("working copy"));
        assert!(!version_at(&app));

        put(&new, &from, &app).unwrap();
        assert!(version_at(&app));
        assert_eq!(fs::read_dir(dir.join("home")).unwrap().count(), 1, "leaves nothing behind");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_newer_versions_count() {
        let at = |v: &str| read(format!("{{\"version\":\"{v}\",\"size\":1,\"sha256\":\"\"}}").as_bytes(), "0.4.0");
        assert!(at("0.5.0").unwrap().is_some());
        assert!(at("0.4.0").unwrap().is_none());
        assert!(at("0.3.9").unwrap().is_none());
        assert!(at("../../x").is_err());
    }
}
