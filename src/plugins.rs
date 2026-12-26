//! Plugins: one extra tab each. A plugin is a page in a web view of its own that has no way to the
//! internet, the disk or the rest of Ledge. What it may do goes through `asked` and is checked there
//! against what was agreed when it was installed.
//!
//! Plugins from repositories the user added are not checked by anyone, so they get less: no internet
//! until it is switched on, the keyboard only after a click, no links, less storage and fewer requests.
//! Ledge draws a notice above their page where they can't reach it.

use crate::{at_dock, close, emit, on_main, signed, state_file, ui, PerDock, ALLOW_KEY, HERE, OPEN};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::NSEvent;
use objc2_foundation::*;
use objc2_web_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

const API: u32 = 1;
const SHOP: &str = "https://raw.githubusercontent.com/Goodmancov2/Ledge-Plugins/main/dist";
const MAX_DATA: usize = 1 << 20;
const MAX_PACKAGE: u64 = 1 << 20;

/// What a plugin is and may do. Fields it doesn't know make Ledge refuse it, so a new permission
/// can never be missed by an old version.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Plugin {
    id: String,
    name: String,
    version: String,
    api: u32,
    height: f64,
    about: String,
    /// The only hosts Ledge will fetch from for it.
    hosts: Vec<String>,
    /// Sites it may open in the browser.
    links: Vec<String>,
    /// May set the colours of a supported monitor's lights. Official plugins only.
    #[serde(default)]
    lights: bool,
    /// May show and control the user's Home Assistant. Official plugins only.
    #[serde(default)]
    home: bool,
    /// The one app it may work with, out of `apps::APPS`. Official plugins only.
    #[serde(default)]
    app: String,
    /// Has a small version of its page for an empty Home. Official plugins only.
    #[serde(default)]
    glance: bool,
    icon: String,
    html: String,
}

/// An installed plugin and where it came from.
#[derive(Clone)]
struct Have {
    /// Names its folder and tab. For official plugins it is their id.
    key: String,
    p: Plugin,
    from: Origin,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct Origin {
    /// "owner/name", or empty for official plugins.
    repo: String,
    /// Whether an unverified plugin may use its hosts.
    net: bool,
    /// The versions of Ledge it works with, as its list last said. Empty if added before 0.6.2.
    min_ledge: String,
    max_ledge: String,
    /// How to use it, as its list last said.
    readme: String,
    /// Its maker hasn't tested it fully, as its list last said.
    beta: bool,
}

impl Have {
    fn official(&self) -> bool {
        self.from.repo.is_empty()
    }

    fn may_light(&self) -> bool {
        self.official() && self.p.lights
    }

    /// The app it may work with, or nothing.
    fn app(&self) -> &str {
        if self.official() && crate::apps::APPS.contains(&self.p.app.as_str()) { &self.p.app } else { "" }
    }

    fn may_home(&self) -> bool {
        self.official() && self.p.home
    }

    fn misfit(&self) -> Option<String> {
        let f = &self.from;
        if f.min_ledge.is_empty() && f.max_ledge.is_empty() { None } else { misfit(&f.min_ledge, &f.max_ledge, &crate::update::here()) }
    }
}

/// An entry in a repository's list.
#[derive(Deserialize, Clone)]
struct Offer {
    /// Filled in by Ledge, never read from the list.
    #[serde(skip)]
    repo: String,
    id: String,
    name: String,
    version: String,
    api: u32,
    about: String,
    hosts: Vec<String>,
    links: Vec<String>,
    #[serde(default)]
    lights: bool,
    #[serde(default)]
    home: bool,
    #[serde(default)]
    app: String,
    size: u64,
    sha256: String,
    /// Kept in the list and not in the package, so a range can grow without a new package.
    #[serde(default)]
    min_ledge: String,
    #[serde(default)]
    max_ledge: String,
    #[serde(default)]
    readme: String,
    #[serde(default)]
    beta: bool,
}

/// Why this version of Ledge is outside a plugin's range, or nothing if it is inside.
/// A short maximum covers everything under it: "0.9" allows 0.9.7.
fn misfit(min: &str, max: &str, here: &str) -> Option<String> {
    let upto = |s: &str| {
        let n = s.split('.').count();
        (n <= 3).then(|| signed::version(&format!("{s}{}", ".4294967295".repeat(3 - n)))).flatten()
    };
    match (signed::version(min), upto(max), signed::version(here)) {
        (Some(a), Some(b), Some(_)) if a > b => Some("The versions of Ledge it lists don't make sense".into()),
        (Some(a), _, Some(h)) if h < a => Some(format!("Needs Ledge {min} or newer")),
        (_, Some(b), Some(h)) if h > b => Some(format!("Made for Ledge {max} and older. It needs an update from its maker")),
        (Some(_), Some(_), Some(_)) => None,
        _ => Some("Doesn't say which versions of Ledge it works with".into()),
    }
}

impl Offer {
    fn misfit(&self) -> Option<String> {
        misfit(&self.min_ledge, &self.max_ledge, &crate::update::here())
    }
}

/// The page on show in one dock. It is thrown away when the tab or the dock closes.
pub struct Page {
    id: String,
    /// The small version on Home.
    glance: bool,
    turn: u64,
    web: Retained<PlugWeb>,
}

thread_local! {
    static HAVE: RefCell<Vec<Have>> = const { RefCell::new(vec![]) };
    static OFFERS: RefCell<Vec<Offer>> = const { RefCell::new(vec![]) };
    static TURN: Cell<u64> = const { Cell::new(0) };
    static WAITING: Cell<u32> = const { Cell::new(0) };
    /// When unverified plugins last asked for something from the internet.
    static ASKS: RefCell<Vec<Instant>> = const { RefCell::new(vec![]) };
    /// When the lights plugin's settings were last changed, as far as Ledge knows.
    static SEEN: Cell<Option<SystemTime>> = const { Cell::new(None) };
    /// The last real click in a plugin page.
    static CLICK: Cell<Option<Instant>> = const { Cell::new(None) };
    /// Where Home Assistant is, how connecting went, and whether that is still going on.
    static HOME: RefCell<Value> = const { RefCell::new(Value::Null) };
}

fn folder() -> PathBuf {
    state_file().with_file_name("plugins")
}

fn id_ok(s: &str) -> bool {
    (1..=24).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// "owner/name", from that or a GitHub address.
pub fn repo_from(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches('/');
    let s = s.strip_prefix("https://").unwrap_or(s);
    let s = s.strip_prefix("github.com/").unwrap_or(s);
    let (owner, name) = s.split_once('/')?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    let ok = (1..=39).contains(&owner.len())
        && owner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && (1..=100).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        && !name.starts_with('.');
    ok.then(|| format!("{owner}/{name}"))
}

/// Folder and tab name. An underscore can't be in an official id, so nothing can pose as one.
fn key_for(repo: &str, id: &str) -> String {
    if repo.is_empty() {
        id.into()
    } else {
        format!("u_{}", &signed::sha256(format!("{}/{id}", repo.to_lowercase()).as_bytes())[..16])
    }
}

fn key_ok(s: &str) -> bool {
    id_ok(&s.replacen("u_", "", 1))
}

/// Text from a stranger's list, without characters that hide or reorder what is shown.
fn plain(s: &str, max: usize) -> String {
    s.chars().filter(|c| c.is_alphanumeric() || " -&'’.,()%/°".contains(*c)).take(max).collect()
}

/// The same for a readme, which may have lines and ordinary punctuation. It is only ever shown as text.
fn readable(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric() || c.is_ascii_graphic() || " \n’‘“”–—…°€£".contains(*c)).take(4000).collect::<String>().trim().into()
}

/// A plain public host name: no ports, numbers-only addresses, wildcards or local names.
fn host_ok(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    s.len() < 100
        && parts.len() > 1
        && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
        && parts.last().is_some_and(|p| p.len() > 1 && p.bytes().all(|b| b.is_ascii_lowercase()) && !["local", "localhost", "internal", "lan", "home"].contains(p))
}

/// Compares text rather than parsing it, so there is no second reading of the address to disagree with.
fn allowed(url: &str, hosts: &[String]) -> bool {
    url.len() < 4096
        && url.bytes().all(|b| b.is_ascii_graphic() && !b"\\\"'<>`{}|^".contains(&b))
        && hosts.iter().any(|h| url.strip_prefix("https://").and_then(|u| u.strip_prefix(h.as_str())).is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?'])))
}

impl Plugin {
    fn read(b: &[u8]) -> Result<Plugin, String> {
        let p: Plugin = serde_json::from_slice(b).map_err(|_| "This plugin needs a newer Ledge.")?;
        if p.api != API {
            return Err("This plugin needs a newer Ledge.".into());
        }
        let ok = id_ok(&p.id)
            && (1..=24).contains(&p.name.chars().count())
            && signed::version(&p.version).is_some()
            && (120.0..=400.0).contains(&p.height)
            && p.hosts.len() <= 8
            && p.links.len() <= 8
            && p.hosts.iter().chain(&p.links).all(|h| host_ok(h))
            && p.icon.starts_with("<svg");
        ok.then_some(p).ok_or_else(|| "This plugin isn't put together correctly.".into())
    }
}

pub fn start() {
    let read = |d: std::fs::DirEntry| {
        let mut p = Plugin::read(&std::fs::read(d.path().join("plugin.json")).ok()?).ok()?;
        let from: Origin = std::fs::read(d.path().join("from.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let key = d.file_name().to_str()?.to_string();
        if !from.repo.is_empty() {
            p.name = plain(&p.name, 24);
        }
        (key == key_for(&from.repo, &p.id)).then_some(Have { key, p, from })
    };
    let mut all: Vec<Have> = std::fs::read_dir(folder()).into_iter().flatten().flatten().filter_map(read).collect();
    all.sort_by(|a, b| (!a.official(), &a.p.name).cmp(&(!b.official(), &b.p.name)));
    HAVE.set(all);
}

/// Unverified plugins only count while other repositories are allowed and theirs is on the list.
fn usable(h: &Have) -> bool {
    h.official() || crate::st(|s| s.saved.other_repos && s.saved.repos.iter().any(|r| r.eq_ignore_ascii_case(&h.from.repo)))
}

fn find(key: &str) -> Option<Have> {
    HAVE.with_borrow(|h| h.iter().find(|h| h.key == key).cloned()).filter(|h| usable(h) && h.misfit().is_none())
}

pub fn has_lights() -> bool {
    HAVE.with_borrow(|h| h.iter().any(|h| h.may_light() && h.misfit().is_none()))
}

/// Whether a plugin that sets the lights is open in some dock.
pub fn lights_on_show() -> bool {
    on_show(|p| find(&p.id).is_some_and(|h| h.may_light()))
}

fn on_show(f: impl Fn(&Page) -> bool) -> bool {
    crate::docks().into_iter().any(|d| at_dock(d, || ui(|u| u.page.borrow().as_ref().is_some_and(&f))) == Some(true))
}

/// The artwork's colours changed. Pages get the colours, never the picture or the song.
pub fn tell_album(colours: &Value) {
    let js = NSString::from_str(&format!("__album({colours})"));
    on_show(|p| {
        if find(&p.id).is_some_and(|h| h.may_light()) {
            unsafe { p.web.evaluateJavaScript_completionHandler(&js, None) };
        }
        false
    });
}

fn changed(key: &str) -> Option<SystemTime> {
    std::fs::metadata(folder().join(key).join("data.json")).and_then(|m| m.modified()).ok()
}

/// The Evnia Lights app shares its settings with the plugin through the plugin's own data file.
/// It has already set the lights, so Ledge only has to know, and show it.
pub fn sync_lights() {
    let Some(h) = HAVE.with_borrow(|h| h.iter().find(|h| h.may_light() && h.misfit().is_none()).cloned()) else { return };
    let at = changed(&h.key);
    if at.is_none() || SEEN.replace(at) == at {
        return;
    }
    let Some(v) = std::fs::read(folder().join(&h.key).join("data.json")).ok().filter(|b| b.len() <= MAX_DATA).and_then(|b| serde_json::from_slice::<Value>(&b).ok()).filter(Value::is_object) else { return };
    crate::lights::synced(&v);
    let js = NSString::from_str(&format!("__data({v})"));
    on_show(|p| {
        if p.id == h.key {
            unsafe { p.web.evaluateJavaScript_completionHandler(&js, None) };
        }
        false
    });
}

/// Tells the docks which plugins there are.
pub fn tell() {
    tell_with("", "");
}

fn tell_with(busy: &str, error: &str) {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let all: Vec<Have> = HAVE.with_borrow(|h| h.clone()).into_iter().filter(usable).collect();
    let have: Vec<Value> = all
        .iter()
        .map(|h| json!({"key": h.key, "name": h.p.name, "version": h.p.version, "height": h.p.height, "hosts": h.p.hosts, "lights": h.p.lights, "home": h.may_home(), "app": h.app(), "glance": h.official() && h.p.glance, "repo": h.from.repo, "net": h.official() || h.from.net, "min": h.from.min_ledge, "max": h.from.max_ledge, "readme": h.from.readme, "beta": h.from.beta, "misfit": h.misfit(), "icon": format!("data:image/svg+xml;base64,{}", STANDARD.encode(&h.p.icon))}))
        .collect();
    let offers: Vec<Value> = OFFERS.with_borrow(|o| {
        o.iter()
            .map(|o| (key_for(&o.repo, &o.id), o))
            .filter(|(k, o)| all.iter().find(|h| h.key == *k).is_none_or(|h| signed::version(&o.version) > signed::version(&h.p.version)))
            .map(|(k, o)| json!({"key": k, "name": o.name, "version": o.version, "about": o.about, "hosts": o.hosts, "lights": o.lights, "home": o.home, "app": o.app, "repo": o.repo, "min": o.min_ledge, "max": o.max_ledge, "readme": o.readme, "beta": o.beta, "misfit": o.misfit()}))
            .collect()
    });
    home_look();
    let looked = OFFERS.with_borrow(|o| !o.is_empty());
    let (allowed, repos) = crate::st(|s| (s.saved.other_repos, s.saved.repos.clone()));
    emit("plugins", &json!({"have": have, "offers": offers, "looked": looked, "busy": busy, "error": error, "others": allowed, "repos": repos, "home": HOME.with_borrow(|h| h.clone())}));
}

fn shop() -> String {
    #[cfg(debug_assertions)]
    if let Ok(s) = std::env::var("LEDGE_SHOP") {
        return s;
    }
    SHOP.into()
}

/// Where a repository keeps its packed plugins.
fn base(repo: &str) -> String {
    #[cfg(debug_assertions)]
    if let (false, Ok(s)) = (repo.is_empty(), std::env::var("LEDGE_OTHER")) {
        return s;
    }
    if repo.is_empty() {
        shop()
    } else {
        format!("https://raw.githubusercontent.com/{repo}/HEAD/dist")
    }
}

/// Reads a list. The official one must be signed; others only have GitHub's word for who wrote them.
fn read_list(repo: &str, b: &[u8]) -> Result<Vec<Offer>, String> {
    #[derive(Deserialize)]
    struct List {
        plugins: Vec<Offer>,
    }
    #[derive(Deserialize)]
    struct Loose {
        body: String,
    }
    let bad = |_| "The list of plugins couldn't be read".to_string();
    let body = if repo.is_empty() { signed::open("ledge plugins", b)? } else { serde_json::from_slice::<Loose>(b).map_err(bad)?.body };
    let l: List = serde_json::from_str(&body).map_err(bad)?;
    let ok = |o: &Offer| o.api == API && id_ok(&o.id) && signed::version(&o.version).is_some() && o.size <= MAX_PACKAGE && (repo.is_empty() || !o.lights && !o.home && o.app.is_empty()) && o.hosts.iter().all(|h| host_ok(h));
    let mut l: Vec<Offer> = l.plugins.into_iter().filter(ok).take(50).collect();
    for o in &mut l {
        o.repo = repo.into();
        o.readme = readable(&o.readme);
        if !repo.is_empty() {
            (o.name, o.about) = (plain(&o.name, 24), plain(&o.about, 100));
        }
    }
    Ok(l)
}

/// Fetches the lists. Only when someone opens the Plugins page or adds a repository.
pub fn browse() {
    tell_with("list", "");
    let mut repos = vec![String::new()];
    crate::st(|s| {
        if s.saved.other_repos {
            repos.extend(s.saved.repos.iter().cloned());
        }
    });
    std::thread::spawn(move || {
        let (mut all, mut wrong) = (vec![], vec![]);
        for r in repos {
            match signed::fetch(&format!("{}/index.json", base(&r)), 1 << 20).and_then(|b| read_list(&r, &b)) {
                Ok(l) => all.extend(l),
                Err(_) if !r.is_empty() => wrong.push(format!("{r} has no plugins that Ledge can read")),
                Err(e) => wrong.push(e),
            }
        }
        on_main(move || {
            OFFERS.set(all);
            learn();
            tell_with("", &wrong.join(". "));
        });
    });
}

/// Takes over the ranges, readmes and beta marks the lists give for what is installed. They may have changed since.
fn learn() {
    OFFERS.with_borrow(|offers| {
        HAVE.with_borrow_mut(|have| {
            for h in have {
                let same = |o: &&Offer| o.version == h.p.version && key_for(&o.repo, &o.id) == h.key;
                let Some(o) = offers.iter().find(same) else { continue };
                if (&h.from.min_ledge, &h.from.max_ledge, &h.from.readme, h.from.beta) == (&o.min_ledge, &o.max_ledge, &o.readme, o.beta) {
                    continue;
                }
                (h.from.min_ledge, h.from.max_ledge, h.from.readme, h.from.beta) = (o.min_ledge.clone(), o.max_ledge.clone(), o.readme.clone(), o.beta);
                if let Err(e) = write(&folder().join(&h.key).join("from.json"), json!(h.from).to_string().as_bytes()) {
                    eprintln!("ledge: could not save: {e}");
                }
            }
        })
    });
}

/// Turns plugins from other repositories on or off. Off stops theirs at once, but keeps them.
pub fn allow_others(on: bool) {
    crate::st(|s| s.saved.other_repos = on);
    crate::save();
    if !on {
        crate::each_dock(|| {
            if ui(|u| u.page.borrow().as_ref().is_some_and(|p| p.id.starts_with("u_"))) == Some(true) {
                hide();
            }
        });
        OFFERS.with_borrow_mut(|o| o.retain(|o| o.repo.is_empty()));
    }
    tell();
}

pub fn add_repo(s: &str) {
    let r = match repo_from(s) {
        None => return tell_with("", "Use the form owner/name, or a GitHub address"),
        Some(r) if r.eq_ignore_ascii_case("Goodmancov2/Ledge-Plugins") => return tell_with("", "The official plugins are already included"),
        Some(r) => r,
    };
    let added = crate::st(|s| {
        let new = s.saved.other_repos && s.saved.repos.len() < 20 && !s.saved.repos.iter().any(|x| x.eq_ignore_ascii_case(&r));
        if new {
            s.saved.repos.push(r);
        }
        new
    });
    if added {
        crate::save();
        browse();
    }
}

/// Takes a repository off the list, and its plugins with it.
pub fn remove_repo(r: &str) {
    crate::st(|s| s.saved.repos.retain(|x| x != r));
    crate::save();
    let gone: Vec<String> = HAVE.with_borrow(|h| h.iter().filter(|h| h.from.repo.eq_ignore_ascii_case(r)).map(|h| h.key.clone()).collect());
    gone.iter().for_each(|k| remove(k));
    OFFERS.with_borrow_mut(|o| o.retain(|o| o.repo != r));
    tell();
}

/// Whether a plugin for this app is installed. What Ledge does with the app outside a page depends on it.
pub fn works_with(app: &str) -> bool {
    HAVE.with_borrow(|h| h.iter().any(|h| h.app() == app && h.misfit().is_none()))
}

/// Finds out whether Home Assistant is connected, once a plugin needs it.
fn home_look() {
    if HOME.with_borrow(|h| h.is_null()) && HAVE.with_borrow(|h| h.iter().any(Have::may_home)) {
        HOME.set(json!({}));
        std::thread::spawn(|| {
            let at = crate::home::at();
            on_main(move || home_is(json!({ "at": at })));
        });
    }
}

fn home_is(v: Value) {
    HOME.set(v);
    tell();
}

pub fn home_connect(url: String, token: String) {
    if !HAVE.with_borrow(|h| h.iter().any(Have::may_home)) {
        return;
    }
    home_is(json!({ "busy": true }));
    std::thread::spawn(move || {
        let r = crate::home::connect(&url, &token);
        let at = crate::home::at();
        on_main(move || home_is(json!({ "at": at, "error": r.err() })));
    });
}

pub fn home_forget() {
    std::thread::spawn(|| {
        crate::home::forget();
        on_main(|| home_is(json!({})));
    });
}

/// Whether someone is at the dock. What was just changed may still arrive as the pointer leaves.
fn in_use() -> bool {
    crate::INSIDE.get() || crate::LEFT.get().is_some_and(|t| t.elapsed().as_millis() < 800) || ui(|u| u.panel.isKeyWindow()).unwrap_or(false)
}

/// Lets an unverified plugin use the hosts it lists, or stops it.
pub fn set_net(key: &str, on: bool) {
    let from = HAVE.with_borrow_mut(|h| {
        let h = h.iter_mut().find(|h| h.key == key && !h.official())?;
        h.from.net = on;
        Some(h.from.clone())
    });
    if let Some(f) = from {
        if let Err(e) = write(&folder().join(key).join("from.json"), json!(f).to_string().as_bytes()) {
            eprintln!("ledge: could not save: {e}");
        }
        tell();
    }
}

/// Installs or updates a plugin, after its permissions were shown and agreed to in Settings.
pub fn get(key: &str) {
    let Some(o) = OFFERS.with_borrow(|l| l.iter().find(|o| key_for(&o.repo, &o.id) == key).cloned()) else { return };
    if let Some(why) = o.misfit() {
        return tell_with("", &why);
    }
    let key = key.to_string();
    tell_with(&key, "");
    std::thread::spawn(move || {
        let r = signed::fetch(&format!("{}/{}-{}.json", base(&o.repo), o.id, o.version), o.size).and_then(|b| check_package(&o, &b).map(|p| (p, b)));
        let (repo, min_ledge, max_ledge, readme, beta) = (o.repo, o.min_ledge, o.max_ledge, o.readme, o.beta);
        on_main(move || {
            let done = r.and_then(|(p, b)| {
                let dir = folder().join(&key);
                // An update starts without internet again if it wants other hosts than before.
                let before = HAVE.with_borrow(|h| h.iter().find(|h| h.key == key).cloned());
                let from = Origin { net: before.is_some_and(|h| h.from.net && h.p.hosts == p.hosts), repo, min_ledge, max_ledge, readme, beta };
                let saved = write(&dir.join("from.json"), json!(from).to_string().as_bytes()).and_then(|_| write(&dir.join("plugin.json"), &b));
                saved.map_err(|e| format!("The plugin couldn't be saved: {e}"))
            });
            match done {
                Ok(()) => {
                    start();
                    tell();
                }
                Err(e) => tell_with("", &e),
            }
        });
    });
}

fn check_package(o: &Offer, b: &[u8]) -> Result<Plugin, String> {
    if b.len() as u64 != o.size || signed::sha256(b) != o.sha256 {
        return Err("The download doesn't match the list. Nothing was installed.".into());
    }
    let mut p = Plugin::read(b)?;
    if !o.repo.is_empty() {
        p.name = plain(&p.name, 24);
    }
    // What was shown in Settings must be what it gets.
    if (&p.id, &p.version, &p.hosts, &p.links, p.lights, p.home, &p.app) != (&o.id, &o.version, &o.hosts, &o.links, o.lights, o.home, &o.app) || (p.lights || p.home || !p.app.is_empty()) && !o.repo.is_empty() {
        return Err("The plugin asks for more than the list says. Nothing was installed.".into());
    }
    Ok(p)
}

/// Removes a plugin and everything it saved.
pub fn remove(id: &str) {
    if !key_ok(id) || !HAVE.with_borrow(|h| h.iter().any(|h| h.key == id)) {
        return;
    }
    crate::each_dock(hide);
    if HAVE.with_borrow(|h| h.iter().any(|h| h.key == id && h.may_light())) {
        crate::lights::release();
    }
    // So does its script in Live.
    if HAVE.with_borrow(|h| h.iter().any(|h| h.key == id && h.app() == "ableton")) {
        std::thread::spawn(crate::ableton::remove);
    }
    // Its access to the home goes with it.
    if HAVE.with_borrow(|h| h.iter().any(|h| h.key == id && h.may_home())) {
        home_forget();
    }
    let _ = std::fs::remove_dir_all(folder().join(id));
    HAVE.with_borrow_mut(|h| h.retain(|h| h.key != id));
    tell();
}

fn write(to: &std::path::Path, b: &[u8]) -> std::io::Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    std::fs::create_dir_all(to.parent().unwrap())?;
    let tmp = to.with_extension("tmp");
    std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?.write_all(b)?;
    std::fs::rename(tmp, to)
}

// ---------- the page

fn place(m: &Value) -> NSRect {
    let f = |k: &str| m[k].as_f64().unwrap_or(0.0).clamp(0.0, 2000.0);
    NSRect::new(NSPoint::new(f("x"), crate::shape::WIN_H - f("y") - f("h")), NSSize::new(f("w"), f("h")))
}

/// Shows a plugin in this dock, or moves it when it is already there.
pub fn show(m: &Value) {
    let (id, glance) = (m["v"].as_str().unwrap_or(""), m["glance"] == true);
    if !OPEN.get() {
        return;
    }
    let same = ui(|u| {
        let p = u.page.borrow();
        let same = p.as_ref().filter(|p| p.id == id && p.glance == glance);
        if let Some(p) = same {
            unsafe { p.web.setPageZoom(m["k"].as_f64().unwrap_or(1.0)) };
            p.web.setFrame(place(m));
        }
        same.is_some()
    });
    if same == Some(true) {
        return;
    }
    hide();
    let Some(p) = find(id).filter(|p| !glance || p.official() && p.p.glance) else { return };
    let Some(web) = page(&p, glance, place(m), m["k"].as_f64().unwrap_or(1.0)) else {
        return crate::emit_here("toast", &json!("This macOS can't keep plugins sealed, so they are off"));
    };
    let turn = TURN.get() + 1;
    TURN.set(turn);
    ui(|u| {
        u.clip.addSubview(&web);
        *u.page.borrow_mut() = Some(Page { id: p.key.clone(), glance, turn, web });
    });
}

/// Closes the plugin page in this dock. Nothing of it keeps running.
pub fn hide() {
    let Some(Some(p)) = ui(|u| u.page.borrow_mut().take()) else { return };
    unsafe {
        p.web.stopLoading();
        p.web.configuration().userContentController().removeAllScriptMessageHandlers();
        p.web.setNavigationDelegate(None);
        // Ends its process now rather than when WebKit gets round to it.
        if p.web.respondsToSelector(objc2::sel!(_close)) {
            let _: () = msg_send![&*p.web, _close];
        }
    }
    p.web.removeFromSuperview();
    if !lights_on_show() {
        crate::lights::closed();
    }
}

fn page(p: &Have, glance: bool, at: NSRect, zoom: f64) -> Option<Retained<PlugWeb>> {
    let mtm = MainThreadMarker::new()?;
    let guard: Retained<Guard> = unsafe { msg_send![Guard::alloc(mtm), init] };
    let web: Retained<PlugWeb> = unsafe {
        let cfg = WKWebViewConfiguration::new(mtm);
        cfg.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        let prefs = cfg.preferences();
        prefs.setJavaScriptCanOpenWindowsAutomatically(false);
        // Private switches that cut the page off below its own policy. Without them no plugin runs.
        if !cfg.respondsToSelector(objc2::sel!(_setAllowedNetworkHosts:)) || !prefs.respondsToSelector(objc2::sel!(_setPeerConnectionEnabled:)) || !prefs.respondsToSelector(objc2::sel!(_setDNSPrefetchingEnabled:)) {
            return None;
        }
        let none = NSSet::<NSString>::new();
        let _: () = msg_send![&*cfg, _setAllowedNetworkHosts: &*none];
        let _: () = msg_send![&*prefs, _setPeerConnectionEnabled: false];
        let _: () = msg_send![&*prefs, _setDNSPrefetchingEnabled: false];
        crate::full_rate(&prefs);
        cfg.userContentController().addScriptMessageHandler_name(ProtocolObject::from_ref(&*guard), ns_string!("plugin"));
        let data = std::fs::read_to_string(folder().join(&p.key).join("data.json")).ok().filter(|d| serde_json::from_str::<Value>(d).is_ok()).unwrap_or("null".into());
        let js = include_str!("../ui/plugin.js").replacen("/*GLANCE*/false", &glance.to_string(), 1).replacen("/*DATA*/null", &data, 1);
        let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(WKUserScript::alloc(mtm), &NSString::from_str(&js), WKUserScriptInjectionTime::AtDocumentStart, true);
        cfg.userContentController().addUserScript(&script);
        msg_send![PlugWeb::alloc(mtm), initWithFrame: at, configuration: &*cfg]
    };
    unsafe {
        let _: () = msg_send![&*web, setValue: &*NSNumber::new_bool(false), forKey: ns_string!("drawsBackground")];
        web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*guard)));
        // The delegate is a weak reference, so the view has to keep it.
        web.ivars().replace(Some(guard));
        web.setPageZoom(zoom);
        web.unregisterDraggedTypes();
        let html = format!(
            "<!doctype html><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src data:; style-src 'unsafe-inline'; script-src 'unsafe-inline'; form-action 'none'; base-uri 'none'\"><style>{}</style>{}",
            include_str!("../ui/plugin.css"),
            p.p.html
        );
        web.loadHTMLString_baseURL(&NSString::from_str(&html), None);
    }
    Some(web)
}

/// Answers a plugin's request. Which plugin it is comes from the web view, never from the message.
fn asked(web: &WKWebView, m: Value) {
    let found = crate::docks().into_iter().find_map(|d| {
        at_dock(d, || ui(|u| u.page.borrow().as_ref().filter(|p| std::ptr::eq::<WKWebView>(&**p.web, web)).map(|p| (p.id.clone(), p.turn, p.glance))).flatten()).map(|(id, turn, glance)| (d, id, turn, glance))
    });
    let Some((dock, id, turn, glance)) = found else { return };
    let Some(p) = find(&id) else { return };
    let p_ok = p.official();
    let clicked = CLICK.get().is_some_and(|t| t.elapsed() < Duration::from_secs(1));
    let url = m["url"].as_str().unwrap_or("").to_string();
    at_dock(dock, || match m["t"].as_str().unwrap_or("") {
        "get" => {
            let n = m["n"].as_u64().unwrap_or(0);
            if !p_ok && !p.from.net {
                return reply(turn, n, Err("Internet is off for this plugin. It can be allowed in Settings, Plugins".into()));
            }
            if !p_ok && too_many() {
                return reply(turn, n, Err("Too many requests. Wait a minute".into()));
            }
            if !allowed(&url, &p.p.hosts) {
                return reply(turn, n, Err("That address isn't in the plugin's list".into()));
            }
            if WAITING.get() >= 6 {
                return reply(turn, n, Err("Too many requests at once".into()));
            }
            WAITING.set(WAITING.get() + 1);
            let here = HERE.get();
            std::thread::spawn(move || {
                let r = signed::get(&url, 1 << 20).map(|b| String::from_utf8_lossy(&b).into_owned());
                on_main(move || {
                    WAITING.set(WAITING.get().saturating_sub(1));
                    at_dock(here, || reply(turn, n, r));
                });
            });
        }
        "save" => {
            let s = m["v"].to_string();
            if s.len() <= if p_ok { MAX_DATA } else { MAX_DATA / 10 } {
                if let Err(e) = write(&folder().join(&id).join("data.json"), s.as_bytes()) {
                    eprintln!("ledge: {id} could not save: {e}");
                }
                if p.may_light() {
                    SEEN.set(changed(&id));
                }
            }
        }
        // Room for something that folds out. The tab goes back to its own height when Ledge starts again.
        "height" if !glance => crate::emit_here("plugHeight", &json!({ "key": id, "v": m["v"].as_f64().unwrap_or(0.0).clamp(120.0, 400.0) })),
        "lights" => {
            let (n, here) = (m["n"].as_u64().unwrap_or(0), HERE.get());
            if !p.may_light() {
                return reply(turn, n, Err("This plugin may not set lights".into()));
            }
            crate::lights::asked(&m, move |r| at_dock(here, || reply(turn, n, r)));
        }
        "app" => {
            let (n, here, app) = (m["n"].as_u64().unwrap_or(0), HERE.get(), p.app().to_string());
            let what = m["do"].as_str().unwrap_or("").to_string();
            if app.is_empty() {
                return reply(turn, n, Err("This plugin may not work with other apps".into()));
            }
            if !crate::apps::only_looks(&what) && !in_use() {
                return reply(turn, n, Err("The dock isn’t in use".into()));
            }
            if (app.as_str(), what.as_str()) == ("ableton", "hold") {
                crate::hold_from_live(crate::ableton::Held::Clip);
                return reply(turn, n, Ok("null".into()));
            }
            let mut m = m;
            if (app.as_str(), what.as_str()) == ("affinity", "shelf") {
                m["v"] = json!(crate::st(|s| s.saved.shelf.clone()));
            }
            if WAITING.get() >= 6 {
                return reply(turn, n, Err("Too many requests at once".into()));
            }
            WAITING.set(WAITING.get() + 1);
            std::thread::spawn(move || {
                let r = crate::apps::asked(&app, &m).map(|v| v.to_string());
                on_main(move || {
                    WAITING.set(WAITING.get().saturating_sub(1));
                    at_dock(here, || reply(turn, n, r));
                });
            });
        }
        "home" => {
            let (n, here) = (m["n"].as_u64().unwrap_or(0), HERE.get());
            if !p.may_home() {
                return reply(turn, n, Err("This plugin may not use Home Assistant".into()));
            }
            if m["do"] == "connect" {
                crate::emit_here("connect", &json!(true));
                return reply(turn, n, Ok("null".into()));
            }
            // Doing something needs the pointer or a key press, so a page can't act by itself.
            if m["do"] == "act" && !in_use() {
                return reply(turn, n, Err("The dock isn’t in use".into()));
            }
            if WAITING.get() >= 6 {
                return reply(turn, n, Err("Too many requests at once".into()));
            }
            WAITING.set(WAITING.get() + 1);
            std::thread::spawn(move || {
                let r = crate::home::asked(&m);
                on_main(move || {
                    WAITING.set(WAITING.get().saturating_sub(1));
                    at_dock(here, || reply(turn, n, r));
                });
            });
        }
        // Only with the pointer in the dock, so a page can't open things while nobody is using it.
        "open" if p_ok && allowed(&url, &p.p.links) && crate::INSIDE.get() => crate::sys::run(Command::new("/usr/bin/open").arg("--").arg(&url)),
        // An unverified page could otherwise take what is being typed in another app.
        "focus" if !glance && (p_ok || clicked) => {
            ALLOW_KEY.set(true);
            ui(|u| {
                u.panel.makeKeyWindow();
                if let Some(p) = &*u.page.borrow() {
                    u.panel.makeFirstResponder(Some(&p.web));
                }
            });
        }
        // From the small version to the whole page.
        "more" if glance && crate::INSIDE.get() => crate::emit_here("tab", &json!(format!("p-{id}"))),
        "close" => {
            crate::PINNED.set(false);
            crate::emit_here("pin", &json!(false));
            close();
        }
        _ => {}
    });
}

/// Unverified plugins share 30 requests a minute.
fn too_many() -> bool {
    ASKS.with_borrow_mut(|a| {
        a.retain(|t| t.elapsed() < Duration::from_secs(60));
        let full = a.len() >= 30;
        if !full {
            a.push(Instant::now());
        }
        full
    })
}

fn reply(turn: u64, n: u64, r: Result<String, String>) {
    let (ok, v) = match r {
        Ok(v) => (true, v),
        Err(e) => (false, e),
    };
    let js = format!("__reply({n},{ok},{})", json!(v));
    ui(|u| {
        if let Some(p) = u.page.borrow().as_ref().filter(|p| p.turn == turn) {
            unsafe { p.web.evaluateJavaScript_completionHandler(&NSString::from_str(&js), None) };
        }
    });
}

define_class!(
    #[unsafe(super(WKWebView))]
    #[thread_kind = MainThreadOnly]
    #[name = "LedgePluginWeb"]
    #[ivars = RefCell<Option<Retained<Guard>>>]
    pub struct PlugWeb;

    impl PlugWeb {
        #[unsafe(method(acceptsFirstMouse:))]
        fn first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            CLICK.set(Some(Instant::now()));
            let _: () = unsafe { msg_send![super(self), mouseDown: e] };
        }
        #[unsafe(method_id(initWithFrame:configuration:))]
        fn init(this: objc2::rc::Allocated<Self>, frame: NSRect, cfg: &WKWebViewConfiguration) -> Retained<Self> {
            let this = this.set_ivars(RefCell::new(None));
            unsafe { msg_send![super(this), initWithFrame: frame, configuration: cfg] }
        }
    }
);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "LedgePluginGuard"]
    pub struct Guard;

    unsafe impl NSObjectProtocol for Guard {}

    unsafe impl WKScriptMessageHandler for Guard {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn receive(&self, _c: &WKUserContentController, m: &WKScriptMessage) {
            let (web, main) = unsafe { (m.webView(), m.frameInfo().isMainFrame()) };
            let v = unsafe { m.body() }.downcast_ref::<NSString>().and_then(|s| serde_json::from_str(&s.to_string()).ok());
            if let (Some(web), Some(v), true) = (web, v, main) {
                asked(&web, v);
            }
        }
    }

    unsafe impl WKNavigationDelegate for Guard {
        // The page Ledge puts in is about:blank. It may not go anywhere else, in any frame.
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(&self, _w: &WKWebView, a: &WKNavigationAction, done: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
            let to = unsafe { a.request() }.URL().and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
            done.call((if to == "about:blank" { WKNavigationActionPolicy::Allow } else { WKNavigationActionPolicy::Cancel },));
        }
    }
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_hosts_over_https() {
        let hosts = vec!["api.example.com".to_string()];
        for good in ["https://api.example.com", "https://api.example.com/a?b=c&d=%20", "https://api.example.com?x=1"] {
            assert!(allowed(good, &hosts), "{good}");
        }
        for bad in [
            "http://api.example.com/", "https://example.com/", "https://api.example.com.evil.com/", "https://api.example.com@evil.com/", "https://api.example.com:8080/",
            "https://evil.com/https://api.example.com/", "https://api.example.com\\@evil.com/", "https://API.example.com/", " https://api.example.com/", "https://api.example.com/\n-o/tmp/x",
            "https://api.example.com/{a,b}", "https://api.example.com#@evil.com/", "file:///etc/passwd", "-o/tmp/x", "",
        ] {
            assert!(!allowed(bad, &hosts), "{bad}");
        }
    }

    #[test]
    fn hosts_must_be_public_names() {
        assert!(host_ok("api.open-meteo.com"));
        for bad in ["localhost", "127.0.0.1", "*.example.com", "printer.local", "a..com", "example.com:80", "Example.com", "2130706433", "x.0x7f"] {
            assert!(!host_ok(bad), "{bad}");
        }
    }

    fn package(extra: &str) -> Vec<u8> {
        format!("{{\"id\":\"x\",\"name\":\"X\",\"version\":\"1.0.0\",\"api\":1,\"height\":200,\"about\":\"\",\"hosts\":[\"a.com\"],\"links\":[],\"icon\":\"<svg/>\",\"html\":\"\"{extra}}}").into_bytes()
    }

    #[test]
    fn packages_must_match_what_was_shown() {
        let b = package("");
        let o = Offer { repo: String::new(), id: "x".into(), name: "X".into(), version: "1.0.0".into(), api: 1, about: String::new(), hosts: vec!["a.com".into()], links: vec![], lights: false, home: false, app: String::new(), size: b.len() as u64, sha256: signed::sha256(&b), min_ledge: "0.5.0".into(), max_ledge: "0.9".into(), readme: String::new(), beta: false };
        assert!(check_package(&o, &b).is_ok());
        assert!(check_package(&Offer { hosts: vec![], ..o.clone() }, &b).is_err());
        assert!(check_package(&Offer { sha256: signed::sha256(b""), ..o.clone() }, &b).is_err());
        let lit = package(",\"lights\":true");
        let l = Offer { lights: true, size: lit.len() as u64, sha256: signed::sha256(&lit), ..o.clone() };
        assert!(check_package(&l, &lit).is_ok());
        assert!(check_package(&Offer { lights: false, ..l.clone() }, &lit).is_err());
        assert!(check_package(&Offer { repo: "a/b".into(), ..l.clone() }, &lit).is_err(), "lights are for official plugins");
        let hm = package(",\"home\":true");
        let h = Offer { home: true, size: hm.len() as u64, sha256: signed::sha256(&hm), ..o.clone() };
        assert!(check_package(&h, &hm).is_ok());
        assert!(check_package(&Offer { home: false, ..h.clone() }, &hm).is_err());
        assert!(check_package(&Offer { repo: "a/b".into(), ..h.clone() }, &hm).is_err(), "homes are for official plugins");
        let ap = package(",\"app\":\"claude\"");
        let a = Offer { app: "claude".into(), size: ap.len() as u64, sha256: signed::sha256(&ap), ..o.clone() };
        assert!(check_package(&a, &ap).is_ok());
        assert!(check_package(&Offer { app: String::new(), ..a.clone() }, &ap).is_err());
        assert!(check_package(&Offer { repo: "a/b".into(), ..a.clone() }, &ap).is_err(), "apps are for official plugins");
        assert!(Plugin::read(&package(",\"allow\":[\"usb\"]")).is_err(), "unknown permissions are refused");
        assert_eq!(readable(" Hi,\u{202e}\u{7}\n- <b>“you”</b> "), "Hi,\n- <b>“you”</b>");
        assert!(read_list("", br#"{"sig":"00","body":"{\"plugins\":[]}"}"#).is_err());
        for bad in ["../x", "X", "", "a/b"] {
            assert!(!id_ok(bad) && !key_ok(bad));
        }
        assert!(!id_ok(&key_for("a/b", "weather")) && key_ok(&key_for("a/b", "weather")));
    }

    #[test]
    fn ledge_versions_in_range() {
        for (min, max, here) in [("0.5.0", "0.9", "0.5.0"), ("0.5.0", "0.9", "0.9.12"), ("0.5.0", "0", "0.99.0"), ("0.6.2", "0.6.2", "0.6.2"), ("0.9.0", "0.10", "0.10.1")] {
            assert_eq!(misfit(min, max, here), None, "{min} {max} {here}");
        }
        for (min, max, here) in [
            ("0.7.0", "0.9", "0.6.2"), ("0.5.0", "0.6.1", "0.6.2"), ("0.5.0", "0.9", "0.10.0"), ("0.5.0", "0.9", "1.0.0"), ("", "", "0.6.2"), ("0.5.0", "", "0.6.2"), ("", "0.9", "0.6.2"),
            ("0.9.0", "0.5", "0.6.2"), ("0.5", "0.9", "0.6.2"), ("0.5.0", "0.9.x", "0.6.2"), ("0.5.0", "1.2.3.4", "0.6.2"), ("0.5.0", "*", "0.6.2"),
        ] {
            assert!(misfit(min, max, here).is_some(), "{min} {max} {here}");
        }
    }

    #[test]
    fn repositories() {
        for good in ["a/b", "https://github.com/a/b", "github.com/a/b/", "https://github.com/a/b.git"] {
            assert_eq!(repo_from(good).as_deref(), Some("a/b"), "{good}");
        }
        for bad in ["a", "a/b/c", "a/..", "a/b?x", "https://evil.com/a/b", "a b/c", "/b", "a/"] {
            assert_eq!(repo_from(bad), None, "{bad}");
        }
        assert_eq!(plain("Wea\u{202e}ther\n<b>", 24), "Weatherb");
    }
}
