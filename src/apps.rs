//! What official plugins may do with other apps. A plugin names one app in its package, and its page can
//! only ask for the things listed here for that app. It never gets a path, a link or a script to run.

use crate::ableton;
use objc2_app_kit::*;
use objc2_foundation::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::collections::HashMap;
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const APPS: [&str; 5] = ["ableton", "obsidian", "resolve", "affinity", "claude"];
type Answer = Result<Value, String>;

fn bundle(app: &str) -> &'static str {
    match app {
        "ableton" => ableton::LIVE,
        "obsidian" => "md.obsidian",
        "resolve" => "com.blackmagic-design.DaVinciResolveLite",
        "affinity" => "com.canva.affinity",
        _ => "com.anthropic.claudefordesktop",
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").unwrap_or_default().into()
}

/// Resolve's two editions have different names.
fn bundles(app: &str) -> Vec<&'static str> {
    if app == "resolve" { vec![bundle(app), "com.blackmagic-design.DaVinciResolve"] } else { vec![bundle(app)] }
}

fn place(app: &str) -> Option<PathBuf> {
    bundles(app).iter().find_map(|b| NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(&NSString::from_str(b))?.path()).map(|p| p.to_string().into())
}

fn running(app: &str) -> Option<i32> {
    bundles(app).iter().find_map(|b| ableton::pid_of(b))
}

/// Which of these apps the user is in, if any.
pub fn front() -> Option<&'static str> {
    let id = NSWorkspace::sharedWorkspace().frontmostApplication()?.bundleIdentifier()?.to_string();
    #[cfg(debug_assertions)]
    let id = std::env::var("LEDGE_FRONT").ok().and_then(|f| std::fs::read_to_string(f).ok()).map_or(id, |s| s.trim().to_string());
    APPS.into_iter().find(|a| bundles(a).contains(&id.as_str()))
}

fn open(what: &str) {
    crate::sys::run(Command::new("/usr/bin/open").arg("--").arg(what));
}

fn launch(app: &str) -> Answer {
    open(&place(app).ok_or("It isn’t on this Mac")?.to_string_lossy());
    Ok(Value::Null)
}

/// Whether asking for this only looks. Everything else needs the pointer in the dock.
pub fn only_looks(what: &str) -> bool {
    ["state", "now", "notes", "luts"].contains(&what)
}

/// Answers a plugin's page. Not on the main thread.
pub fn asked(app: &str, m: &Value) -> Answer {
    let (what, v) = (m["do"].as_str().unwrap_or(""), &m["v"]);
    match (app, what) {
        (_, "open") => launch(app),
        ("ableton", _) => live(what, v),
        ("obsidian", _) => notes(what, v),
        ("resolve", _) => resolve(what, v),
        ("affinity", _) => luts(what, v),
        ("claude", _) => claude(what, v),
        _ => Err("unknown".into()),
    }
}

/// Presses a menu item of an app that may be behind others.
fn menu(app: &str, path: &[&str]) -> Answer {
    let pid = running(app).ok_or("It isn’t open")?;
    if !ableton::allowed() {
        ableton::allow();
        return Err("Allow Ledge under Accessibility, then try again".into());
    }
    ableton::menu(pid, path).then_some(Value::Null).ok_or_else(|| format!("{} can’t be used right now", path.last().unwrap_or(&"That")))
}

// ---------- Ableton Live ----------

fn live(what: &str, v: &Value) -> Answer {
    match what {
        "state" => Ok(ableton::state()),
        "setup" => ableton::install().map(|_| ableton::state()),
        "now" | "play" | "start" | "record" | "loop" | "metronome" | "undo" | "redo" => ableton::transport(what).ok_or_else(|| "Live didn’t answer".into()),
        "tempo" => ableton::transport(&format!("tempo {:.2}", v.as_f64().filter(|t| (20.0..=999.0).contains(t)).ok_or("tempo")?)).ok_or_else(|| "Live didn’t answer".into()),
        "settings" => {
            if !ableton::allowed() {
                ableton::allow();
                return Err("Allow Ledge under Accessibility, then try again".into());
            }
            ableton::settings().map(|_| Value::Null).ok_or_else(|| "Live’s settings didn’t open".into())
        }
        _ => Err("unknown".into()),
    }
}

// ---------- Obsidian ----------

struct Vault {
    id: String,
    path: PathBuf,
    ts: u64,
}

/// Obsidian's own list of vaults, the last used first.
fn vaults() -> Vec<Vault> {
    let v: Value = std::fs::read(home().join("Library/Application Support/obsidian/obsidian.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut all: Vec<Vault> = v["vaults"].as_object().into_iter().flatten().filter_map(|(id, v)| Some(Vault { id: id.clone(), path: v["path"].as_str()?.into(), ts: v["ts"].as_u64().unwrap_or(0) })).collect();
    all.sort_by_key(|v| std::cmp::Reverse(v.ts));
    all
}

/// Every note, as its path in the vault and when it last changed. Hidden folders are Obsidian's own.
fn walk(root: &Path, dir: &Path, depth: u8, into: &mut Vec<(String, u64)>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let (name, Ok(kind)) = (e.file_name().to_string_lossy().into_owned(), e.file_type()) else { continue };
        if name.starts_with('.') || into.len() >= 20_000 {
            continue;
        }
        if kind.is_dir() && depth < 12 {
            walk(root, &e.path(), depth + 1, into);
        } else if kind.is_file() && name.ends_with(".md") {
            let at = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
            if let Ok(p) = e.path().strip_prefix(root) {
                into.push((p.to_string_lossy().into_owned(), at));
            }
        }
    }
}

/// Notes whose name has every word, those that begin with the first one ahead, then the newest.
fn find(all: Vec<(String, u64)>, q: &str) -> Vec<(String, u64)> {
    let q = q.to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    let title = |p: &str| p.rsplit('/').next().unwrap_or(p).trim_end_matches(".md").to_lowercase();
    let mut hits: Vec<(u8, (String, u64))> = all
        .into_iter()
        .filter_map(|n| {
            let (t, p) = (title(&n.0), n.0.to_lowercase());
            let rank = if words.iter().all(|w| t.contains(w)) { !t.starts_with(words.first().unwrap_or(&"")) as u8 } else if words.iter().all(|w| p.contains(w)) { 2 } else { return None };
            Some((rank, n))
        })
        .collect();
    hits.sort_by(|a, b| a.0.cmp(&b.0).then(b.1 .1.cmp(&a.1 .1)));
    hits.into_iter().take(20).map(|h| h.1).collect()
}

fn code(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn notes(what: &str, v: &Value) -> Answer {
    let all = vaults();
    if what == "state" {
        return Ok(json!({ "found": place("obsidian").is_some(), "vaults": all.iter().map(|v| json!([v.id, v.path.file_name().unwrap_or_default().to_string_lossy()])).collect::<Vec<_>>() }));
    }
    let vault = all.iter().find(|x| v["vault"] == x.id.as_str()).ok_or("That vault isn’t in Obsidian any more")?;
    let text = |k: &str, most: usize| v[k].as_str().filter(|s| s.len() <= most).map(str::to_string);
    let go = |act: &str, rest: String| {
        open(&format!("obsidian://{act}?vault={}{rest}", code(&vault.id)));
        Ok(Value::Null)
    };
    match what {
        "notes" => {
            std::fs::read_dir(&vault.path).map_err(|_| "Ledge can’t read that vault. macOS may be asking to allow it")?;
            let mut list = vec![];
            walk(&vault.path, &vault.path, 0, &mut list);
            Ok(json!(find(list, &text("q", 200).unwrap_or_default())))
        }
        "note" => {
            let p = text("path", 1000).filter(|p| !p.split('/').any(|x| x == "..") && vault.path.join(p).is_file()).ok_or("That note is gone")?;
            go("open", format!("&file={}", code(p.trim_end_matches(".md"))))
        }
        "today" => go("daily", String::new()),
        "new" => go("new", format!("&name={}", code("Untitled"))),
        "search" => go("search", format!("&query={}", code(&text("q", 200).unwrap_or_default()))),
        // Obsidian writes it, so its own settings for daily notes count.
        "jot" => go("daily", format!("&append=true&silent=true&content={}", code(&text("text", 4000).filter(|t| !t.trim().is_empty()).ok_or("There is nothing to add")?))),
        _ => Err("unknown".into()),
    }
}

// ---------- Claude ----------

fn claude(what: &str, _: &Value) -> Answer {
    let link = match what {
        "state" => {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
            let mut all: Vec<Value> = std::fs::read_dir(home().join(".claude/sessions")).into_iter().flatten().flatten()
                // Only the session files. The others there are none of Ledge's business.
                .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                .filter_map(|e| serde_json::from_slice::<Value>(&std::fs::read(e.path()).ok()?).ok())
                .filter(|s| s["kind"] == "interactive" && s["pid"].as_i64().is_some_and(|p| alive(p as i32)))
                .map(|s| json!({ "name": s["name"], "folder": s["cwd"].as_str().and_then(|c| c.rsplit('/').next()), "status": s["status"], "ago": now.saturating_sub(s["statusUpdatedAt"].as_u64().or(s["updatedAt"].as_u64()).unwrap_or(now)) }))
                .collect();
            all.sort_by_key(|s| (s["status"] == "idle", s["ago"].as_u64()));
            return Ok(json!({ "found": place("claude").is_some(), "running": running("claude").is_some(), "sessions": all.into_iter().take(12).collect::<Vec<_>>() }));
        }
        "chat" => "claude://claude.ai/new?surface=chat",
        "code" => "claude://code/new",
        "waiting" => "claude://code/needs-input",
        "last" => "claude://code/continue?session=last",
        "show" => "claude://code/main-window",
        _ => return Err("unknown".into()),
    };
    open(link);
    Ok(Value::Null)
}

fn alive(pid: i32) -> bool {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    // Signal 0 sends nothing. It only says whether the process is there.
    pid > 0 && unsafe { kill(pid, 0) } == 0
}

// ---------- DaVinci Resolve ----------

/// Its scripting is only in the paid version, so this presses its own menus.
fn resolve(what: &str, v: &Value) -> Answer {
    let path: &[&str] = match what {
        "state" => return Ok(json!({ "found": place("resolve").is_some(), "running": running("resolve").is_some(), "allowed": ableton::allowed() })),
        "allow" => {
            ableton::allow();
            return Ok(Value::Null);
        }
        "play" => &["Playback", "Play Forward"],
        "stop" => &["Playback", "Stop"],
        "loop" => &["Playback", "Loop/Unloop"],
        "undo" => &["Edit", "Undo"],
        "redo" => &["Edit", "Redo"],
        "marker" => &["Mark", "Add Marker"],
        "snap" => &["Timeline", "Snapping"],
        "page" => {
            let p = ["Media", "Cut", "Edit", "Fusion", "Color", "Fairlight", "Deliver"].into_iter().find(|p| v == p).ok_or("unknown")?;
            menu("resolve", &["Workspace", "Switch to Page", p])?;
            return launch("resolve");
        }
        _ => return Err("unknown".into()),
    };
    menu("resolve", path)
}

// ---------- LUTs, for Affinity ----------

fn lut_dir() -> PathBuf {
    home().join("Library/Application Support/Ledge/LUTs")
}

struct Lut {
    size: usize,
    cube: bool,
    low: [f32; 3],
    high: [f32; 3],
    rows: Vec<[f32; 3]>,
}

fn read_lut(text: &str) -> Option<Lut> {
    let mut l = Lut { size: 0, cube: false, low: [0.0; 3], high: [1.0; 3], rows: vec![] };
    let three = |s: &str| { let v: Vec<f32> = s.split_whitespace().map(str::parse).collect::<Result<_, _>>().ok()?; <[f32; 3]>::try_from(v).ok().filter(|v| v.iter().all(|x| x.is_finite())) };
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (key, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        match key {
            "LUT_3D_SIZE" | "LUT_1D_SIZE" => (l.size, l.cube) = (rest.trim().parse().ok()?, key == "LUT_3D_SIZE"),
            "DOMAIN_MIN" => l.low = three(rest)?,
            "DOMAIN_MAX" => l.high = three(rest)?,
            _ if key.starts_with(|c: char| c.is_ascii_alphabetic()) => {}
            _ => l.rows.push(three(line)?),
        }
    }
    let want = if l.cube { l.size.checked_pow(3)? } else { l.size };
    ((2..=65536).contains(&l.size) && l.rows.len() == want).then_some(l)
}

impl Lut {
    fn at(&self, c: [f32; 3]) -> [f32; 3] {
        let p: [f32; 3] = std::array::from_fn(|i| ((c[i] - self.low[i]) / (self.high[i] - self.low[i]).max(1e-6)).clamp(0.0, 1.0) * (self.size - 1) as f32);
        let (lo, n) = (p.map(|x| (x as usize).min(self.size - 2)), self.size);
        let f: [f32; 3] = std::array::from_fn(|i| p[i] - lo[i] as f32);
        if !self.cube {
            return std::array::from_fn(|i| self.rows[lo[i]][i] * (1.0 - f[i]) + self.rows[lo[i] + 1][i] * f[i]);
        }
        let mut out = [0.0; 3];
        for k in 0..8usize {
            let bit = |i: usize| k >> i & 1;
            let w: f32 = (0..3).map(|i| if bit(i) == 1 { f[i] } else { 1.0 - f[i] }).product();
            // Red changes fastest in a .cube file.
            let row = self.rows[(lo[0] + bit(0)) + n * ((lo[1] + bit(1)) + n * (lo[2] + bit(2)))];
            (0..3).for_each(|i| out[i] += row[i] * w);
        }
        out
    }
}

/// A small dusk scene to try a LUT on: sky, sun, skin tones and shadow, 32 by 14.
pub fn scene() -> Vec<[f32; 3]> {
    let mix = |a: [f32; 3], b: [f32; 3], k: f32| -> [f32; 3] { std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k.clamp(0.0, 1.0)) };
    (0..14 * 32)
        .map(|i| {
            let (x, y) = ((i % 32) as f32 / 31.0, (i / 32) as f32 / 13.0);
            let hill = 0.68 + 0.1 * (x * 5.0).sin();
            if y > hill {
                return mix([0.30, 0.36, 0.20], [0.08, 0.10, 0.09], (y - hill) * 3.0);
            }
            let sky = mix([0.22, 0.40, 0.68], [0.93, 0.68, 0.48], y / 0.7);
            mix([1.0, 0.92, 0.74], sky, (((x - 0.72) * 2.3).powi(2) + (y - 0.5).powi(2)).sqrt() * 5.0 - 0.6)
        })
        .collect()
}

fn swatch(l: Option<&Lut>) -> String {
    scene().into_iter().flat_map(|c| l.map_or(c, |l| l.at(c))).map(|x| format!("{:02x}", (x.clamp(0.0, 1.0) * 255.0).round() as u8)).collect()
}

/// The names in the folder. What a page sends back has to be one of them, so it can't point anywhere else.
fn lut_names() -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(lut_dir()).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.starts_with('.') && n.to_lowercase().ends_with(".cube")).collect();
    all.sort_by_key(|n| n.to_lowercase());
    all.truncate(200);
    all
}

fn load(p: &Path) -> Option<Lut> {
    p.metadata().ok().filter(|m| m.len() < 64 << 20)?;
    read_lut(&String::from_utf8_lossy(&std::fs::read(p).ok()?))
}

/// What a LUT does to the scene. Kept until the file changes, because a page asks every few seconds.
fn picture(p: &Path) -> Option<String> {
    type Seen = HashMap<PathBuf, (SystemTime, Option<String>)>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let at = p.metadata().and_then(|m| m.modified()).ok()?;
    if let Some((_, s)) = SEEN.lock().ok()?.get_or_insert_default().get(p).filter(|(t, _)| *t == at) {
        return s.clone();
    }
    let s = load(p).map(|l| swatch(Some(&l)));
    SEEN.lock().ok()?.get_or_insert_default().insert(p.into(), (at, s.clone()));
    s
}

fn luts(what: &str, v: &Value) -> Answer {
    let named = || lut_names().into_iter().find(|n| v == n.as_str()).map(|n| lut_dir().join(n)).ok_or("That LUT is gone");
    match what {
        "state" => Ok(json!({ "found": place("affinity").is_some(), "running": running("affinity").is_some(), "allowed": ableton::allowed(), "plain": swatch(None) })),
        "luts" => Ok(json!(lut_names().into_iter().map(|n| json!([n, picture(&lut_dir().join(&n))])).collect::<Vec<_>>())),
        "folder" => {
            std::fs::create_dir_all(lut_dir()).map_err(|e| e.to_string())?;
            open(&lut_dir().to_string_lossy());
            Ok(Value::Null)
        }
        // The ones waiting on Ledge's shelf, copied.
        "shelf" => {
            let on = v.as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from);
            let mut n = 0;
            for p in on.filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cube"))) {
                if load(&p).is_none() {
                    return Err(format!("{} isn’t a LUT Ledge can read", p.file_name().unwrap_or_default().to_string_lossy()));
                }
                let data = std::fs::read(&p).map_err(|e| e.to_string())?;
                ableton::keep(&lut_dir(), &p.file_stem().unwrap_or_default().to_string_lossy(), "cube", &data)?;
                n += 1;
            }
            if n > 0 { Ok(json!(n)) } else { Err("Drop .cube files on the notch first".into()) }
        }
        "remove" => {
            let p = named()?;
            // To the Bin, so it can come back.
            NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy())), None).map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "apply" => {
            let p = named()?;
            menu("affinity", &["Pixel", "New Adjustment Layer", "LUT…"])?;
            let pid = running("affinity").ok_or("It isn’t open")?;
            ableton::front(pid);
            ableton::choose_file(pid, "Load LUT", &p, Duration::from_secs(4)).map(|_| Value::Null)
        }
        _ => Err("unknown".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luts_are_read() {
        let mut t = String::from("# made up\nTITLE \"Swap\"\nLUT_3D_SIZE 2\n");
        for b in 0..2 { for g in 0..2 { for r in 0..2 { t += &format!("{b} {g} {r}\n"); } } }
        let l = read_lut(&t).unwrap();
        // Red and blue change places.
        assert_eq!(l.at([1.0, 0.25, 0.0]), [0.0, 0.25, 1.0]);
        assert_eq!(l.at([2.0, -1.0, 0.5]), [0.5, 0.0, 1.0]);
        let one = read_lut("LUT_1D_SIZE 3\n0 0 0\n0.8 0.5 0.2\n1 1 1").unwrap();
        assert_eq!(one.at([0.5, 0.5, 0.5]), [0.8, 0.5, 0.2]);
        for bad in ["", "LUT_3D_SIZE 2\n0 0 0", "LUT_3D_SIZE 99999999\n0 0 0", "LUT_1D_SIZE 1\n0 0 0", "LUT_1D_SIZE 2\n0 0 0\nnan 0 0", "LUT_1D_SIZE 2\n0 0\n1 1 1"] {
            assert!(read_lut(bad).is_none(), "{bad}");
        }
        assert_eq!(swatch(None).len(), 14 * 32 * 6);
    }

    #[test]
    fn notes_are_found() {
        let all = |q: &str| find(vec![("Work/Plan.md".into(), 1), ("Garden plan.md".into(), 9), ("plan/Old.md".into(), 5), ("Planets.md".into(), 3)], q).into_iter().map(|n| n.0).collect::<Vec<_>>();
        assert_eq!(all("plan"), ["Planets.md", "Work/Plan.md", "Garden plan.md", "plan/Old.md"]);
        assert_eq!(all("plan gar"), ["Garden plan.md"]);
        assert_eq!(all("")[0], "Garden plan.md");
        assert_eq!(code("a b&c=é/#"), "a%20b%26c%3D%C3%A9%2F%23");
    }

    #[test]
    fn nothing_else_is_done() {
        for app in APPS {
            assert!(asked(app, &json!({"do": "rm -rf"})).is_err());
        }
        assert!(asked("resolve", &json!({"do": "page", "v": "Quit"})).is_err());
        assert!(asked("ableton", &json!({"do": "tempo", "v": "120\nx"})).is_err());
        assert!(asked("obsidian", &json!({"do": "note", "v": {"vault": "none", "path": "../x"}})).is_err());
        assert!(only_looks("state") && !only_looks("jot") && !only_looks("apply"));
    }

    /// HOME=<a made-up home> cargo test apps_by_hand -- --ignored --nocapture
    #[test]
    #[ignore]
    fn apps_by_hand() {
        let ask = |app: &str, m: Value| println!("{app} {m}\n   {}", match asked(app, &m) { Ok(v) => v.to_string().chars().take(300).collect(), Err(e) => format!("refused: {e}") });
        ask("ableton", json!({"do": "setup"}));
        ask("ableton", json!({"do": "now"}));
        ableton::remove();
        ask("ableton", json!({"do": "state"}));
        ask("obsidian", json!({"do": "state"}));
        let v = vaults();
        ask("obsidian", json!({"do": "notes", "v": {"vault": v[0].id, "q": "projects"}}));
        ask("obsidian", json!({"do": "note", "v": {"vault": v[0].id, "path": "../x.md"}}));
        ask("claude", json!({"do": "state"}));
        let cube = std::env::temp_dir().join("Warm.cube");
        std::fs::write(&cube, "LUT_1D_SIZE 2\n0.1 0 0\n1 0.9 0.7\n").unwrap();
        ask("affinity", json!({"do": "shelf", "v": [cube]}));
        ask("affinity", json!({"do": "shelf", "v": ["/etc/hosts"]}));
        ask("affinity", json!({"do": "luts"}));
        ask("affinity", json!({"do": "remove", "v": "../state.json"}));
    }
}
