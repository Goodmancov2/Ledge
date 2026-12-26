//! Plugins: one extra tab each. A plugin is a page in a web view of its own that has no way to the
//! internet, the disk or the rest of Ledge. What it may do goes through `asked` and is checked there
//! against what was agreed when it was installed.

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
    icon: String,
    html: String,
}

/// An entry in the official list.
#[derive(Deserialize, Clone)]
struct Offer {
    id: String,
    name: String,
    version: String,
    api: u32,
    about: String,
    hosts: Vec<String>,
    links: Vec<String>,
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
struct Shop {
    sig: String,
    body: String,
}

/// The page on show in one dock. It is thrown away when the tab or the dock closes.
pub struct Page {
    id: String,
    turn: u64,
    web: Retained<PlugWeb>,
}

thread_local! {
    static HAVE: RefCell<Vec<Plugin>> = const { RefCell::new(vec![]) };
    static OFFERS: RefCell<Vec<Offer>> = const { RefCell::new(vec![]) };
    static TURN: Cell<u64> = const { Cell::new(0) };
    static WAITING: Cell<u32> = const { Cell::new(0) };
}

fn folder() -> PathBuf {
    state_file().with_file_name("plugins")
}

fn id_ok(s: &str) -> bool {
    (1..=24).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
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
    let mut all: Vec<Plugin> = std::fs::read_dir(folder())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|d| Plugin::read(&std::fs::read(d.path().join("plugin.json")).ok()?).ok().filter(|p| d.file_name().to_str() == Some(&p.id)))
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    HAVE.set(all);
}

/// Tells the docks which plugins there are.
pub fn tell() {
    tell_with("", "");
}

fn tell_with(busy: &str, error: &str) {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let have = HAVE.with_borrow(|h| h.iter().map(|p| json!({"id": p.id, "name": p.name, "version": p.version, "height": p.height, "hosts": p.hosts, "icon": format!("data:image/svg+xml;base64,{}", STANDARD.encode(&p.icon))})).collect::<Vec<_>>());
    let offers = OFFERS.with_borrow(|o| {
        o.iter()
            .filter(|o| HAVE.with_borrow(|h| h.iter().find(|p| p.id == o.id).is_none_or(|p| signed::version(&o.version) > signed::version(&p.version))))
            .map(|o| json!({"id": o.id, "name": o.name, "version": o.version, "about": o.about, "hosts": o.hosts, "links": o.links}))
            .collect::<Vec<_>>()
    });
    let looked = OFFERS.with_borrow(|o| !o.is_empty());
    emit("plugins", &json!({"have": have, "offers": offers, "looked": looked, "busy": busy, "error": error}));
}

fn shop() -> String {
    #[cfg(debug_assertions)]
    if let Ok(s) = std::env::var("LEDGE_SHOP") {
        return s;
    }
    SHOP.into()
}

fn read_shop(b: &[u8]) -> Result<Vec<Offer>, String> {
    #[derive(Deserialize)]
    struct List {
        plugins: Vec<Offer>,
    }
    let s: Shop = serde_json::from_slice(b).map_err(|_| "The list of plugins couldn't be read. Try again later.")?;
    signed::check("ledge plugins", s.body.as_bytes(), s.sig.as_bytes())?;
    let l: List = serde_json::from_str(&s.body).map_err(|_| "The list of plugins needs a newer Ledge.")?;
    Ok(l.plugins.into_iter().filter(|o| o.api == API && id_ok(&o.id) && signed::version(&o.version).is_some() && o.size <= MAX_PACKAGE).collect())
}

/// Fetches the official list. Only when someone asks to see it.
pub fn browse() {
    tell_with("list", "");
    std::thread::spawn(|| {
        let r = signed::fetch(&format!("{}/index.json", shop()), 1 << 20).and_then(|b| read_shop(&b));
        on_main(move || match r {
            Ok(o) => {
                OFFERS.set(o);
                tell();
            }
            Err(e) => tell_with("", &e),
        });
    });
}

/// Installs or updates a plugin, after its permissions were shown and agreed to in Settings.
pub fn get(id: &str) {
    let Some(o) = OFFERS.with_borrow(|l| l.iter().find(|o| o.id == id).cloned()) else { return };
    tell_with(id, "");
    std::thread::spawn(move || {
        let r = signed::fetch(&format!("{}/{}-{}.json", shop(), o.id, o.version), o.size).and_then(|b| check_package(&o, &b).map(|p| (p, b)));
        on_main(move || {
            let done = r.and_then(|(p, b)| {
                let dir = folder().join(&p.id);
                write(&dir.join("plugin.json"), &b).map_err(|e| format!("The plugin couldn't be saved: {e}"))?;
                Ok(p)
            });
            match done {
                Ok(p) => {
                    HAVE.with_borrow_mut(|h| {
                        h.retain(|x| x.id != p.id);
                        h.push(p);
                        h.sort_by(|a, b| a.name.cmp(&b.name));
                    });
                    tell();
                }
                Err(e) => tell_with("", &e),
            }
        });
    });
}

fn check_package(o: &Offer, b: &[u8]) -> Result<Plugin, String> {
    if b.len() as u64 != o.size || signed::sha256(b) != o.sha256 {
        return Err("The download doesn't match the signed list. Nothing was installed.".into());
    }
    let p = Plugin::read(b)?;
    // What was shown in Settings must be what it gets.
    if (&p.id, &p.version, &p.hosts, &p.links) != (&o.id, &o.version, &o.hosts, &o.links) {
        return Err("The plugin asks for more than the list says. Nothing was installed.".into());
    }
    Ok(p)
}

/// Removes a plugin and everything it saved.
pub fn remove(id: &str) {
    if !id_ok(id) || !HAVE.with_borrow(|h| h.iter().any(|p| p.id == id)) {
        return;
    }
    crate::each_dock(hide);
    let _ = std::fs::remove_dir_all(folder().join(id));
    HAVE.with_borrow_mut(|h| h.retain(|p| p.id != id));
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
    let id = m["v"].as_str().unwrap_or("");
    if !OPEN.get() {
        return;
    }
    let same = ui(|u| {
        let p = u.page.borrow();
        let same = p.as_ref().filter(|p| p.id == id);
        if let Some(p) = same {
            p.web.setFrame(place(m));
        }
        same.is_some()
    });
    if same == Some(true) {
        return;
    }
    hide();
    let Some(p) = HAVE.with_borrow(|h| h.iter().find(|p| p.id == id).cloned()) else { return };
    let Some(web) = page(&p, place(m), m["k"].as_f64().unwrap_or(1.0)) else {
        return crate::emit_here("toast", &json!("This macOS can't keep plugins sealed, so they are off"));
    };
    let turn = TURN.get() + 1;
    TURN.set(turn);
    ui(|u| {
        u.clip.addSubview(&web);
        *u.page.borrow_mut() = Some(Page { id: p.id.clone(), turn, web });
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
}

fn page(p: &Plugin, at: NSRect, zoom: f64) -> Option<Retained<PlugWeb>> {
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
        let data = std::fs::read_to_string(folder().join(&p.id).join("data.json")).ok().filter(|d| serde_json::from_str::<Value>(d).is_ok()).unwrap_or("null".into());
        let js = include_str!("../ui/plugin.js").replacen("/*DATA*/null", &data, 1);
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
            p.html
        );
        web.loadHTMLString_baseURL(&NSString::from_str(&html), None);
    }
    Some(web)
}

/// Answers a plugin's request. Which plugin it is comes from the web view, never from the message.
fn asked(web: &WKWebView, m: Value) {
    let found = crate::docks().into_iter().find_map(|d| {
        at_dock(d, || ui(|u| u.page.borrow().as_ref().filter(|p| std::ptr::eq::<WKWebView>(&**p.web, web)).map(|p| (p.id.clone(), p.turn))).flatten()).map(|(id, turn)| (d, id, turn))
    });
    let Some((dock, id, turn)) = found else { return };
    let Some(p) = HAVE.with_borrow(|h| h.iter().find(|p| p.id == id).cloned()) else { return };
    let url = m["url"].as_str().unwrap_or("").to_string();
    at_dock(dock, || match m["t"].as_str().unwrap_or("") {
        "get" => {
            let n = m["n"].as_u64().unwrap_or(0);
            if !allowed(&url, &p.hosts) {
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
            if s.len() <= MAX_DATA {
                if let Err(e) = write(&folder().join(&id).join("data.json"), s.as_bytes()) {
                    eprintln!("ledge: {id} could not save: {e}");
                }
            }
        }
        // Only with the pointer in the dock, so a page can't open things while nobody is using it.
        "open" if allowed(&url, &p.links) && crate::INSIDE.get() => crate::sys::run(Command::new("/usr/bin/open").arg("--").arg(&url)),
        "focus" => {
            ALLOW_KEY.set(true);
            ui(|u| {
                u.panel.makeKeyWindow();
                if let Some(p) = &*u.page.borrow() {
                    u.panel.makeFirstResponder(Some(&p.web));
                }
            });
        }
        "close" => {
            crate::PINNED.set(false);
            crate::emit_here("pin", &json!(false));
            close();
        }
        _ => {}
    });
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
        let o = Offer { id: "x".into(), name: "X".into(), version: "1.0.0".into(), api: 1, about: String::new(), hosts: vec!["a.com".into()], links: vec![], size: b.len() as u64, sha256: signed::sha256(&b) };
        assert!(check_package(&o, &b).is_ok());
        assert!(check_package(&Offer { hosts: vec![], ..o.clone() }, &b).is_err());
        assert!(check_package(&Offer { sha256: signed::sha256(b""), ..o.clone() }, &b).is_err());
        assert!(Plugin::read(&package(",\"allow\":[\"usb\"]")).is_err(), "unknown permissions are refused");
        assert!(read_shop(br#"{"sig":"00","body":"{\"plugins\":[]}"}"#).is_err());
        for bad in ["../x", "X", "", "a/b"] {
            assert!(!id_ok(bad));
        }
    }
}
