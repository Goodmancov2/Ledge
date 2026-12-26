//! Holding things dragged out of Ableton Live. A drag from Live's browser carries a file, but a clip
//! or a device carries only a private marker. So the notes of a clip come from a small script that
//! runs inside Live, and a device is saved by pressing its own Save Preset button.
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_app_kit::*;
use objc2_foundation::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::ffi::c_void;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const MARKER: &str = "com.ableton.privatePboardType";
pub const LIVE: &str = "com.ableton.live";
const SCRIPT: &str = include_str!("ableton/__init__.py");

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Held {
    Clip,
    Device,
}

/// What a drag from Live holds, when it isn't simply a file.
pub fn held(pb: &NSPasteboard) -> Option<Held> {
    let types = pb.types()?;
    if !types.iter().any(|t| t.to_string() == MARKER) {
        return None;
    }
    // Only clips say which view they come from.
    let html = pb.stringForType(unsafe { NSPasteboardTypeHTML }).map(|s| s.to_string()).unwrap_or_default();
    Some(if html.contains("drag-source") { Held::Clip } else { Held::Device })
}

fn home() -> PathBuf {
    std::env::var_os("HOME").unwrap_or_default().into()
}

fn door() -> PathBuf {
    home().join("Library/Application Support/Ledge/live.sock")
}

// ---------- the User Library ----------

/// The value of the first `<key Value="…" />` after `from`.
fn value(xml: &str, from: &str, key: &str) -> Option<String> {
    let rest = &xml[xml.find(from)?..];
    let rest = &rest[rest.find(&format!("<{key} Value=\""))? + key.len() + 9..];
    let v = &rest[..rest.find('"')?];
    Some(v.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
}

/// Live lets you move its User Library, and notes where it is in its settings.
fn library() -> Option<PathBuf> {
    let mut all: Vec<_> = std::fs::read_dir(home().join("Library/Preferences/Ableton"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|d| d.path().join("Library.cfg"))
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .collect();
    all.sort();
    let set = all.pop().and_then(|(_, p)| {
        let xml = std::fs::read_to_string(p).ok()?;
        Some(PathBuf::from(value(&xml, "<UserLibrary>", "ProjectPath")?).join(value(&xml, "<UserLibrary>", "ProjectName")?))
    });
    set.into_iter().chain([home().join("Music/Ableton/User Library")]).find(|p| p.is_dir())
}

fn script_dir() -> Option<PathBuf> {
    Some(library()?.join("Remote Scripts/Ledge"))
}

pub fn install() -> Result<(), String> {
    let dir = script_dir().ok_or("Open Live once first, so it makes its User Library")?;
    std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join("__init__.py"), SCRIPT)).map_err(|e| e.to_string())
}

/// Takes out only what `install` put there, and what Python made from it.
pub fn remove() {
    let Some(dir) = script_dir() else { return };
    let _ = std::fs::remove_file(dir.join("__init__.py"));
    let _ = std::fs::remove_dir_all(dir.join("__pycache__"));
    let _ = std::fs::remove_dir(dir);
}

/// For Settings. Only looked at while that page is open.
pub fn state() -> Value {
    let found = NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(&NSString::from_str(LIVE)).is_some();
    if !found {
        return json!({"found": false});
    }
    let mut script = script_dir().map(|d| d.join("__init__.py")).filter(|p| p.exists());
    if let Some(p) = script.as_ref().filter(|p| std::fs::read_to_string(p).is_ok_and(|s| s != SCRIPT)) {
        // Left by an older Ledge.
        if std::fs::write(p, SCRIPT).is_err() {
            script = None;
        }
    }
    json!({
        "found": true,
        "script": script.is_some(),
        "running": live().is_some(),
        "answers": script.is_some() && UnixStream::connect(door()).is_ok(),
        "allowed": allowed(),
    })
}

pub fn pid_of(bundle: &str) -> Option<i32> {
    NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(bundle)).firstObject().map(|a| a.processIdentifier())
}

fn live() -> Option<i32> {
    pid_of(LIVE)
}

// ---------- clips ----------

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Answer {
    Clips { clips: Vec<Clip> },
    /// Several in the Arrangement, with nothing to say which.
    Several,
    None,
    Error { why: String },
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Clip {
    Midi { name: String, beats: f64, notes: Vec<[f64; 5]> },
    Audio { file: String },
}

fn ask(what: &str) -> Result<String, String> {
    let mut s = UnixStream::connect(door()).map_err(|_| "Set up the Ableton Live plugin first")?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    let mut text = String::new();
    s.write_all(what.as_bytes()).and_then(|_| s.read_to_string(&mut text)).map_err(|_| "Live didn’t answer")?;
    Ok(text)
}

/// Presses something in Live's transport, or nothing for "now", and says how it stands.
pub fn transport(what: &str) -> Option<Value> {
    serde_json::from_str(&ask(what).ok()?).ok()
}

/// The clips selected in Live, as files. Side by side in the Arrangement they are one file per track.
/// An audio clip is its own sample, where it already is.
pub fn clips(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let clips = match serde_json::from_str(&ask("held")?).map_err(|_| "Live’s answer made no sense")? {
        Answer::Clips { clips } => clips,
        Answer::Several => return Err("To hold several clips, press ⌘L in Live to loop them, then try again".into()),
        Answer::None => return Err("No clip is selected in Live".into()),
        Answer::Error { why } => return Err(why),
    };
    let mut files: Vec<PathBuf> = vec![];
    for c in clips {
        let p = match c {
            Clip::Midi { name, beats, notes } => keep(dir, &name, "mid", &midi(&name, beats, &notes))?,
            Clip::Audio { file } => file.into(),
        };
        if p.is_file() && !files.contains(&p) {
            files.push(p);
        }
    }
    if files.is_empty() { Err("That clip’s sample is missing".into()) } else { Ok(files) }
}

/// Writes a file under a name that is free. The same thing again is the same file.
pub fn keep(dir: &Path, name: &str, ext: &str, data: &[u8]) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let clean: String = name.chars().map(|c| if c == '/' || c == ':' || c.is_control() { '-' } else { c }).take(80).collect();
    let clean = clean.trim().trim_start_matches('.');
    let clean = if clean.is_empty() { "Untitled" } else { clean };
    for n in 1.. {
        let p = dir.join(if n == 1 { format!("{clean}.{ext}") } else { format!("{clean} {n}.{ext}") });
        match std::fs::read(&p) {
            Ok(old) if old == data => return Ok(p),
            Ok(_) => continue,
            Err(_) if p.exists() => continue,
            Err(_) => return std::fs::write(&p, data).map(|_| p).map_err(|e| e.to_string()),
        }
    }
    unreachable!()
}

const PPQ: f64 = 960.0;

/// A type 0 MIDI file. It has no tempo, so nothing asks to change the tempo of your project.
fn midi(name: &str, beats: f64, notes: &[[f64; 5]]) -> Vec<u8> {
    fn len(out: &mut Vec<u8>, v: u32) {
        for s in [21, 14, 7] {
            if v >> s > 0 {
                out.push((v >> s & 0x7f) as u8 | 0x80);
            }
        }
        out.push((v & 0x7f) as u8);
    }
    let tick = |b: f64| (b.max(0.0) * PPQ).round().min(0x0fff_ffff as f64) as u32;
    // Offs sort before ons, so a repeated note isn't cut short.
    let mut events: Vec<(u32, u8, u8, u8)> = vec![];
    for &[pitch, at, long, vel, off] in notes {
        let (p, start) = (pitch.clamp(0.0, 127.0) as u8, tick(at));
        events.push((start, 0x90, p, vel.round().clamp(1.0, 127.0) as u8));
        events.push((tick(at + long).max(start + 1), 0x80, p, off.round().clamp(0.0, 127.0) as u8));
    }
    events.sort();
    let mut t = vec![0, 0xff, 0x03];
    len(&mut t, name.len() as u32);
    t.extend(name.as_bytes());
    let mut now = 0;
    for (at, what, pitch, vel) in events {
        len(&mut t, at - now);
        t.extend([what, pitch, vel]);
        now = at;
    }
    len(&mut t, tick(beats).saturating_sub(now));
    t.extend([0xff, 0x2f, 0]);
    let mut out = b"MThd\0\0\0\x06\0\0\0\x01".to_vec();
    out.extend((PPQ as u16).to_be_bytes());
    out.extend(b"MTrk");
    out.extend((t.len() as u32).to_be_bytes());
    out.extend(t);
    out
}

// ---------- devices ----------

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
    fn AXUIElementCreateApplication(pid: i32) -> *mut AnyObject;
    fn AXUIElementCopyElementAtPosition(app: *const c_void, x: f32, y: f32, out: *mut *mut AnyObject) -> i32;
    fn AXUIElementCopyAttributeValue(el: *const c_void, name: *const c_void, out: *mut *mut AnyObject) -> i32;
    fn AXUIElementPerformAction(el: *const c_void, name: *const c_void) -> i32;
    fn CGEventCreateKeyboardEvent(source: *const c_void, key: u16, down: bool) -> *mut AnyObject;
    fn CGEventPostToPid(pid: i32, event: *const c_void);
    fn CGEventKeyboardSetUnicodeString(event: *const c_void, len: usize, s: *const u16);
    fn CFEqual(a: *const c_void, b: *const c_void) -> u8;
    fn CGEventSetFlags(event: *const c_void, flags: u64);
}

type Obj = Retained<AnyObject>;

/// Foundation objects stand in for their Core Foundation twins.
fn raw<T: ?Sized + objc2::Message>(o: &T) -> *const c_void {
    (o as *const T).cast()
}

pub fn allowed() -> bool {
    unsafe { AXIsProcessTrustedWithOptions(std::ptr::null()) != 0 }
}

/// Has macOS ask. An update changes Ledge's signature, so the old answer is cleared first:
/// otherwise the switch would look on and do nothing.
pub fn allow() {
    if allowed() {
        return;
    }
    if let Some(id) = NSBundle::mainBundle().bundleIdentifier() {
        let _ = std::process::Command::new("/usr/bin/tccutil").args(["reset", "Accessibility", &id.to_string()]).output();
    }
    unsafe {
        let options: Obj = msg_send![class!(NSDictionary), dictionaryWithObject: &*NSNumber::new_bool(true), forKey: ns_string!("AXTrustedCheckOptionPrompt")];
        AXIsProcessTrustedWithOptions(raw(&*options));
    }
}

fn get(el: &AnyObject, name: &str) -> Option<Obj> {
    let mut out = std::ptr::null_mut();
    unsafe {
        AXUIElementCopyAttributeValue(raw(el), raw(&*NSString::from_str(name)), &mut out);
        Retained::from_raw(out)
    }
}

fn text(el: &AnyObject, name: &str) -> String {
    get(el, name).and_then(|o| o.downcast::<NSString>().ok()).map(|s| s.to_string()).unwrap_or_default()
}

fn save_button(el: &AnyObject) -> Option<Obj> {
    let kids = get(el, "AXChildren")?.downcast::<NSArray>().ok()?;
    kids.iter().find(|k| text(k, "AXRole") == "AXButton" && [text(k, "AXTitle"), text(k, "AXDescription")].iter().any(|t| t == "Save Preset"))
}

fn presets(dir: &Path, into: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match e.file_type() {
            Ok(t) if t.is_dir() => presets(&e.path(), into),
            Ok(t) if t.is_file() && !e.file_name().to_string_lossy().starts_with('.') => into.push(e.path()),
            _ => {}
        }
    }
}

fn same(a: &AnyObject, b: &AnyObject) -> bool {
    unsafe { CFEqual(raw(a), raw(b)) != 0 }
}

fn kids(el: &AnyObject) -> Vec<Obj> {
    get(el, "AXChildren").and_then(|k| k.downcast::<NSArray>().ok()).map(|k| k.iter().collect()).unwrap_or_default()
}

pub fn front(pid: i32) {
    #[allow(deprecated)]
    if let Some(a) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
        a.activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps);
    }
}

fn press(el: &AnyObject) -> bool {
    unsafe { AXUIElementPerformAction(raw(el), raw(ns_string!("AXPress"))) == 0 }
}

/// Presses a menu item, by the names on the way to it. "Undo" also finds "Undo Cut".
pub fn menu(pid: i32, path: &[&str]) -> bool {
    let Some(mut el) = (unsafe { Retained::from_raw(AXUIElementCreateApplication(pid)) }).and_then(|a| get(&a, "AXMenuBar")) else { return false };
    for name in path {
        let all = kids(&el);
        let named = |exact: bool| all.iter().find(|i| { let t = text(i, "AXTitle"); if exact { t == *name } else { t.strip_prefix(name).is_some_and(|r| r.starts_with(' ')) } });
        let Some(item) = named(true).or_else(|| named(false)).cloned() else { return false };
        // An item's list hangs under it as its only child.
        let list = kids(&item).into_iter().find(|k| text(k, "AXRole") == "AXMenu");
        if name == path.last().unwrap() {
            return get(&item, "AXEnabled").and_then(|e| e.downcast::<NSNumber>().ok()).is_none_or(|n| n.as_bool()) && press(&item);
        }
        let Some(list) = list else { return false };
        el = list;
    }
    false
}

/// The first element inside `el` that fits.
fn within(el: &AnyObject, depth: u8, fits: &dyn Fn(&AnyObject) -> bool) -> Option<Obj> {
    let all = kids(el);
    all.iter().find(|k| fits(k)).cloned().or_else(|| if depth == 0 { None } else { all.iter().find_map(|k| within(k, depth - 1, fits)) })
}

/// Presses a button in an app that opens a file chooser, and chooses a file in it. Each step waits until
/// what it needs is there and gives up otherwise, so nothing is ever typed into something else.
pub fn choose_file(pid: i32, button: &str, file: &Path, patience: Duration) -> Result<(), String> {
    let app = unsafe { Retained::from_raw(AXUIElementCreateApplication(pid)) }.ok_or("The app can’t be reached")?;
    let wait = |fits: &dyn Fn(&AnyObject) -> bool, depth: u8| {
        let t0 = Instant::now();
        loop {
            if let Some(e) = within(&app, depth, fits) {
                return Some(e);
            }
            if t0.elapsed() > patience {
                return None;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
    };
    let titled = |e: &AnyObject, t: &str| [text(e, "AXTitle"), text(e, "AXDescription")].iter().any(|x| x.starts_with(t));
    let b = wait(&|e| text(e, "AXRole") == "AXButton" && titled(e, button), 8).ok_or("The LUT layer was added, but its panel didn’t show")?;
    press(&b);
    let is = |e: &AnyObject, role: &str| text(e, "AXRole") == role;
    wait(&|e| is(e, "AXButton") && titled(e, "Cancel"), 10).ok_or("The file chooser didn’t open")?;
    let post = |code: u16, flags: u64, typed: &[u16]| unsafe {
        for down in [true, false] {
            if let Some(e) = Retained::from_raw(CGEventCreateKeyboardEvent(std::ptr::null(), code, down)) {
                CGEventSetFlags(raw(&*e), flags);
                if !typed.is_empty() {
                    CGEventKeyboardSetUnicodeString(raw(&*e), typed.len(), typed.as_ptr());
                }
                CGEventPostToPid(pid, raw(&*e));
            }
        }
    };
    let by_hand = "Choose the LUT in the window that opened";
    // File names in the list are text fields too. The right one is new, and takes the keyboard.
    let focus = || get(&app, "AXFocusedUIElement").filter(|e| is(e, "AXTextField"));
    let (before, t0) = (focus(), Instant::now());
    // ⌘⇧G, sent to this app alone, opens the field that takes a path.
    post(5, 0x0012_0000, &[]);
    let field = loop {
        match focus() {
            Some(f) if !before.as_ref().is_some_and(|b| same(b, &f)) => break f,
            _ if t0.elapsed() > patience => return Err(by_hand.into()),
            _ => std::thread::sleep(Duration::from_millis(80)),
        }
    };
    std::thread::sleep(Duration::from_millis(200));
    // What was there is selected, so typing replaces it. A key event carries 20 letters at most.
    let path = file.to_string_lossy().into_owned();
    for part in path.encode_utf16().collect::<Vec<_>>().chunks(20) {
        post(0, 0, part);
        std::thread::sleep(Duration::from_millis(30));
    }
    std::thread::sleep(Duration::from_millis(400));
    if text(&field, "AXValue") != path {
        return Err(by_hand.into());
    }
    post(36, 0, &[]);
    let t0 = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(200));
        // Open works only once a file is chosen.
        let open = within(&app, 10, &|e| is(e, "AXButton") && (text(e, "AXTitle") == "Open") && get(e, "AXEnabled").and_then(|v| v.downcast::<NSNumber>().ok()).is_some_and(|n| n.as_bool()));
        if !focus().is_some_and(|f| same(&f, &field)) && open.is_some_and(|b| press(&b)) {
            return Ok(());
        }
        if t0.elapsed() > patience {
            return Err(by_hand.into());
        }
    }
}

/// Opens Live's settings from its own menu, wherever this version keeps them.
pub fn settings() -> Option<()> {
    let pid = live()?;
    let kids = |el: &AnyObject| get(el, "AXChildren")?.downcast::<NSArray>().ok();
    let app = unsafe { Retained::from_raw(AXUIElementCreateApplication(pid)) }?;
    let menu = kids(&*kids(&*get(&app, "AXMenuBar")?)?.iter().nth(1)?)?.iter().next()?;
    let item = kids(&menu)?.iter().find(|i| text(i, "AXMenuItemCmdChar") == ",")?;
    #[allow(deprecated)]
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?.activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps);
    unsafe { AXUIElementPerformAction(raw(&*item), raw(ns_string!("AXPress"))) };
    Some(())
}

/// Saves the device at a point of the screen (from its top left) and keeps the preset.
/// Takes a moment, so not on the main thread.
pub fn device(at: (f64, f64), dir: &Path) -> Result<PathBuf, String> {
    let pid = live().ok_or("Live isn’t open")?;
    let button = unsafe {
        let app = Retained::from_raw(AXUIElementCreateApplication(pid)).ok_or("Live can’t be reached")?;
        let mut hit = std::ptr::null_mut();
        AXUIElementCopyElementAtPosition(raw(&*app), at.0 as f32, at.1 as f32, &mut hit);
        // The nearest device around what was dragged, so a device in a rack comes without the rack.
        let mut el = Retained::from_raw(hit);
        let mut found = None;
        while let Some(e) = el {
            found = save_button(&e);
            if found.is_some() {
                break;
            }
            el = get(&e, "AXParent");
        }
        found.ok_or("Ledge can hold clips, instruments and effects from Live")?
    };
    let library = library().ok_or("Live’s User Library is missing")?.join("Presets");
    let (mut before, start) = (vec![], Instant::now());
    presets(&library, &mut before);
    let before: std::collections::HashSet<_> = before.into_iter().collect();
    unsafe { AXUIElementPerformAction(raw(&*button), raw(ns_string!("AXPress"))) };
    let mut size = 0;
    let made = loop {
        std::thread::sleep(Duration::from_millis(100));
        let mut now = vec![];
        presets(&library, &mut now);
        if let Some(p) = now.into_iter().find(|p| !before.contains(p)) {
            // Wait until Live has finished writing it.
            let n = p.metadata().map_or(0, |m| m.len());
            if n > 0 && n == size {
                break p;
            }
            size = n;
        }
        if start.elapsed() > Duration::from_secs(6) {
            return Err("Live didn’t save that device".into());
        }
    };
    let data = std::fs::read(&made).map_err(|e| e.to_string())?;
    let part = |s: Option<&std::ffi::OsStr>| s.unwrap_or_default().to_string_lossy().into_owned();
    let kept = keep(dir, &part(made.file_stem()), &part(made.extension()), &data)?;
    // Live is now waiting for a name. Escape there puts the new preset in the Bin, so the library stays as it was.
    unsafe {
        for down in [true, false] {
            if let Some(e) = Retained::from_raw(CGEventCreateKeyboardEvent(std::ptr::null(), 53, down)) {
                CGEventPostToPid(pid, raw(&*e));
            }
        }
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_library() {
        let xml = r#"<A><UserLibrary><LibraryProject Id="0"><ProjectName Value="User &amp; Co" /><ProjectPath Value="/a b" /></LibraryProject></UserLibrary></A>"#;
        assert_eq!(value(xml, "<UserLibrary>", "ProjectName").unwrap(), "User & Co");
        assert_eq!(value(xml, "<UserLibrary>", "ProjectPath").unwrap(), "/a b");
        assert_eq!(value("<A>", "<UserLibrary>", "ProjectPath"), None);
    }

    #[test]
    fn writes_midi() {
        let m = midi("Hi", 4.0, &[[60.0, 1.0, 1.0, 100.0, 64.0], [60.0, 0.0, 1.0, 0.4, 0.0]]);
        assert_eq!(&m[..14], b"MThd\0\0\0\x06\0\0\0\x01\x03\xc0");
        assert_eq!(u32::from_be_bytes(m[18..22].try_into().unwrap()) as usize, m.len() - 22);
        // Name, on, off, on, off, then two more beats to the end.
        let want = [0, 0xff, 3, 2, b'H', b'i', 0, 0x90, 60, 1, 0x87, 0x40, 0x80, 60, 0, 0, 0x90, 60, 100, 0x87, 0x40, 0x80, 60, 64, 0x8f, 0, 0xff, 0x2f, 0];
        assert_eq!(&m[22..], want);
    }

    /// With Live open: LEDGE_AT=x,y cargo test on_the_real_live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn on_the_real_live() {
        let dir = std::env::temp_dir().join("ledge-live");
        println!("allowed {}, library {:?}", allowed(), library());
        if let Some((x, y)) = std::env::var("LEDGE_AT").ok().as_deref().and_then(|s| s.split_once(',')) {
            println!("device {:?}", device((x.parse().unwrap(), y.parse().unwrap()), &dir));
        } else {
            println!("clips {:?}", clips(&dir));
        }
    }

    #[test]
    fn keeps_files_apart() {
        let d = std::env::temp_dir().join(format!("ledge-keep-{}", std::process::id()));
        let k = |n: &str, b: &[u8]| keep(&d, n, "mid", b).unwrap().file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(k("a/b", b"1"), "a-b.mid");
        assert_eq!(k("a/b", b"1"), "a-b.mid");
        assert_eq!(k("a/b", b"2"), "a-b 2.mid");
        assert_eq!(k("../..", b"1"), "-...mid");
        assert_eq!(k("", b"1"), "Untitled.mid");
        std::fs::remove_dir_all(d).unwrap();
    }
}
