mod ableton;
mod apps;
mod clip;
mod corners;
mod img;
mod home;
mod lights;
mod media;
mod plugins;
mod screens;
mod shape;
mod signed;
mod sys;
mod timers;
mod update;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use objc2_web_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::SystemTime;
use timers::Timer;

/// Width of the drawn notch on displays that have none.
const FAKE_NOTCH: f64 = 190.0;

/// One dock on one screen. Clipboard, shelf, timers and settings are shared; whether it is
/// open, where it was carried and so on belong to each dock.
struct Ui {
    id: u32,
    panel: Retained<Panel>,
    web: Retained<Web>,
    clip: Retained<NSView>,
    page: RefCell<Option<plugins::Page>>,
    layers: shape::Layers,
    drag: Retained<DragSource>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Prefs {
    /// "notch" or "pill"
    shape: String,
    /// Pill only: points below the top of the screen.
    pill_gap: f64,
    /// "hover" or "click"
    open_on: String,
    show_music: bool,
    show_timers: bool,
    over_fullscreen: bool,
    sound: String,
    record_clips: bool,
    max_clips: usize,
    /// Pomodoro lengths in minutes.
    focus: i64,
    rest: i64,
    long_rest: i64,
    pomo_auto: bool,
    /// Raise the edge where the pointer enters.
    ripple: bool,
    /// Middle of the dock, in points from the middle of the screen.
    x: f64,
    /// Closed size for each shape. 0 fits the contents.
    notch_w: f64,
    notch_h: f64,
    pill_w: f64,
    pill_h: f64,
    /// Size of the open dock, 1 = standard.
    scale: f64,
    /// Black rounded corners on every display, over all apps.
    corners: bool,
    corner_radius: f64,
    /// Seconds unused before a carried dock flies home. 0 = never.
    home_after: f64,
    /// The screen that rings and answers the shortcut. Empty = the one with the menu bar.
    main_screen: String,
    /// Other screens with a dock of their own.
    more_screens: Vec<String>,
    /// Look for a new version once a day.
    updates: bool,
    /// A tab with Ableton Live's transport, while Live is open and Ledge's script is chosen in it.
    /// The same in one row on Home.
    live_home: bool,
    /// List plugins that their makers call untested.
    beta_plugins: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            shape: "notch".into(),
            pill_gap: 10.0,
            open_on: "hover".into(),
            show_music: true,
            show_timers: true,
            over_fullscreen: true,
            sound: "Glass".into(),
            record_clips: true,
            max_clips: 60,
            focus: 25,
            rest: 5,
            long_rest: 15,
            pomo_auto: false,
            ripple: true,
            x: 0.0,
            notch_w: 0.0,
            notch_h: 0.0,
            pill_w: 0.0,
            pill_h: 0.0,
            scale: 1.0,
            corners: false,
            corner_radius: 20.0,
            home_after: 5.0,
            main_screen: String::new(),
            more_screens: vec![],
            updates: true,
            live_home: true,
            beta_plugins: false,
        }
    }
}

const MAX_W: f64 = 600.0;
const HEIGHTS: (f64, f64) = (22.0, 64.0);
const MAX_GAP: f64 = 120.0;

impl Prefs {
    fn pill(&self) -> bool {
        self.shape == "pill"
    }

    fn tidy(&mut self) {
        let size = |v: f64, lo: f64, hi: f64| if v > 0.0 { v.clamp(lo, hi).round() } else { 0.0 };
        self.pill_gap = self.pill_gap.clamp(0.0, MAX_GAP).round();
        self.x = self.x.clamp(-10_000.0, 10_000.0).round();
        self.scale = self.scale.clamp(0.8, 1.2);
        self.home_after = self.home_after.clamp(0.0, 3600.0);
        self.corner_radius = self.corner_radius.clamp(6.0, 60.0).round();
        for w in [&mut self.notch_w, &mut self.pill_w] {
            *w = size(*w, 60.0, MAX_W);
        }
        for h in [&mut self.notch_h, &mut self.pill_h] {
            *h = size(*h, HEIGHTS.0, HEIGHTS.1);
        }
        self.max_clips = self.max_clips.clamp(10, 500);
        for m in [&mut self.focus, &mut self.rest, &mut self.long_rest] {
            *m = (*m).clamp(1, 180);
        }
    }

    /// Everything the adjust mode can change, back to how it shipped. Keeps the chosen shape.
    fn reset_place(&mut self) {
        let d = Prefs::default();
        (self.x, self.pill_gap, self.scale) = (d.x, d.pill_gap, d.scale);
        (self.notch_w, self.notch_h, self.pill_w, self.pill_h) = (0.0, 0.0, 0.0, 0.0);
    }
}

/// A part of the dock held by the pointer in adjust mode.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Body,
    Left,
    Right,
    Bottom,
}

#[derive(Clone, Copy)]
struct Grab {
    part: Part,
    from: NSPoint,
    /// x, gap, w, h when it was picked up, and where they are now.
    start: [f64; 4],
    now: [f64; 4],
    centred: bool,
}

/// A press on the dock that may turn into carrying it somewhere.
#[derive(Clone, Copy)]
struct Carry {
    since: f64,
    from: NSPoint,
    lifted: bool,
    /// Distance from the screen's middle and top.
    start: (f64, f64),
    now: (f64, f64),
}

/// What survives a restart. Clipboard history deliberately does not,
/// apart from text the user pinned.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    shelf: Vec<String>,
    timers: Vec<Timer>,
    pins: Vec<String>,
    /// Calendar events hidden from the dock: (key, end time). The calendar itself is never changed.
    hidden: Vec<(String, i64)>,
    /// Whether plugins may come from `repos`, which nobody checks.
    other_repos: bool,
    repos: Vec<String>,
    /// Set while the monitor's lights take their colours from the artwork.
    lights: Option<lights::Follow>,
    /// Colours that keep moving while the plugin is closed.
    moving: Option<lights::Moving>,
    prefs: Prefs,
}

struct State {
    saved: Saved,
    clips: clip::Clips,
    next_id: u64,
    ring_ticks: u32,
}

/// A value kept separately for every dock.
struct Per<T: Copy> {
    all: RefCell<BTreeMap<u32, T>>,
    first: T,
}

impl<T: Copy> Per<T> {
    const fn new(first: T) -> Self {
        Per { all: RefCell::new(BTreeMap::new()), first }
    }
}

trait PerDock<T> {
    fn get(&'static self) -> T;
    fn replace(&'static self, v: T) -> T;
    fn set(&'static self, v: T) {
        self.replace(v);
    }
}

impl<T: Copy + 'static> PerDock<T> for std::thread::LocalKey<Per<T>> {
    fn get(&'static self) -> T {
        self.with(|p| p.all.borrow().get(&HERE.get()).copied().unwrap_or(p.first))
    }
    fn replace(&'static self, v: T) -> T {
        self.with(|p| p.all.borrow_mut().insert(HERE.get(), v).unwrap_or(p.first))
    }
}

thread_local! {
    static UI: RefCell<Vec<Rc<Ui>>> = const { RefCell::new(Vec::new()) };
    /// The dock being worked on. Everything below marked `Per` is looked up through it.
    static HERE: Cell<u32> = const { Cell::new(0) };
    static SOUND: RefCell<Option<Retained<NSSound>>> = const { RefCell::new(None) };
    /// Last value of things that are only sent when they change, for docks added later.
    static LAST: RefCell<HashMap<String, Value>> = RefCell::new(HashMap::new());
    static ST: RefCell<Option<State>> = const { RefCell::new(None) };
    static OPEN: Per<bool> = const { Per::new(false) };
    /// Keep open although the pointer is elsewhere (hotkey, ringing).
    static STICKY: Per<bool> = const { Per::new(false) };
    static PINNED: Per<bool> = const { Per::new(false) };
    static ALLOW_KEY: Per<bool> = const { Per::new(false) };
    static AWAY: Per<u32> = const { Per::new(0) };
    /// Closed width that fits the contents, and the least they need.
    static CLOSED_W: Per<(f64, f64)> = const { Per::new((FAKE_NOTCH, 60.0)) };
    static ADJUST: Per<bool> = const { Per::new(false) };
    static GRAB: Per<Option<Grab>> = const { Per::new(None) };
    /// The window sliding: (start time, from, to).
    static GLIDE: Per<Option<(f64, NSPoint, NSPoint)>> = const { Per::new(None) };
    /// Where the user carried the dock, as distances from the screen's middle and top. None at home.
    static ELSEWHERE: Per<Option<(f64, f64)>> = const { Per::new(None) };
    static CARRY: Per<Option<Carry>> = const { Per::new(None) };
    static CARRIED: Per<f64> = const { Per::new(0.0) };
    /// Flying home: a notch stays a pill until it arrives.
    static LANDING: Per<bool> = const { Per::new(false) };
    static UNUSED: Per<f64> = const { Per::new(0.0) };
    /// Set while the dock is hidden in the screen's edge.
    static TUCK: Per<Option<Tuck>> = const { Per::new(None) };
    /// Where the hidden dock is: its middle from the middle of the window and on the screen, and its width.
    static TUCK_AT: Per<(f64, f64, f64)> = const { Per::new((0.0, 0.0, FAKE_NOTCH)) };
    /// When the dock last came back out of the edge.
    static BACK: Per<f64> = const { Per::new(-10.0) };
    /// The app in front that a dock was last told about.
    static FRONT: Per<Option<&'static str>> = const { Per::new(None) };
    /// Stand-in pointer for tests: position and whether the button is down.
    static FAKE_MOUSE: Cell<Option<(NSPoint, bool)>> = const { Cell::new(None) };
    static OPEN_SIZE: Per<(f64, f64)> = const { Per::new((620.0, 200.0)) };
    /// Where the shape is (or is heading), in screen coordinates.
    static AREA: Per<NSRect> = const { Per::new(NSRect::ZERO) };
    static INSIDE: Per<bool> = const { Per::new(false) };
    /// When the pointer last left a dock.
    static LEFT: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    static ICONS: RefCell<HashMap<String, (Option<SystemTime>, Option<String>)>> = RefCell::new(HashMap::new());
    static SCREENS: RefCell<Vec<screens::Screen>> = const { RefCell::new(Vec::new()) };
    static DRAGGING: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Where the button last went down, from the top left of the main screen: what a drag from Live began on.
    static PRESSED: Cell<(f64, f64)> = const { Cell::new((0.0, 0.0)) };
    /// Something from Live is over a dock.
    static FROM_LIVE: Cell<Option<ableton::Held>> = const { Cell::new(None) };
}

// ---------- plumbing ----------

pub fn on_main(f: impl FnOnce() + Send + 'static) {
    dispatch2::DispatchQueue::main().exec_async(f);
}

fn later(ms: u64, f: impl FnOnce() + Send + 'static) {
    let here = HERE.get();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(ms));
        on_main(move || at_dock(here, f));
    });
}

/// Runs `f` for one dock.
fn at_dock<R>(id: u32, f: impl FnOnce() -> R) -> R {
    let was = HERE.replace(id);
    let r = f();
    HERE.set(was);
    r
}

fn docks() -> Vec<u32> {
    UI.with_borrow(|u| u.iter().map(|u| u.id).collect())
}

fn each_dock(f: impl Fn()) {
    docks().into_iter().for_each(|d| at_dock(d, &f));
}

/// Sends an event to every dock.
pub fn emit(kind: &str, v: &Value) {
    if ["media", "events", "stats", "volume", "update"].contains(&kind) {
        LAST.with_borrow_mut(|l| {
            let mut v = v.clone();
            // Artwork is only sent when it changes.
            if kind == "media" && v["art"].is_null() {
                v["art"] = l.get(kind).map_or(Value::Null, |o| o["art"].clone());
            }
            l.insert(kind.into(), v);
        });
    }
    if let ("media", Some(a)) = (kind, v["art"].as_str().filter(|a| !a.is_empty())) {
        lights::art(a);
    }
    each_dock(|| emit_here(kind, v));
}

/// Sends an event to this dock only.
fn emit_here(kind: &str, v: &Value) {
    eval(&format!("ledge.on({},{})", json!(kind), v));
}

fn eval(js: &str) {
    ui(|u| unsafe { u.web.evaluateJavaScript_completionHandler(&NSString::from_str(js), None) });
}

fn ui<R>(f: impl FnOnce(&Ui) -> R) -> Option<R> {
    let u = UI.with_borrow(|u| u.iter().find(|u| u.id == HERE.get()).cloned());
    u.map(|u| f(&u))
}

fn sound(play: bool) {
    SOUND.with_borrow(|s| s.as_ref().map(|s| if play { s.play() } else { s.stop() }));
}

fn ringing() -> bool {
    st(|s| s.saved.timers.iter().any(|t| t.ringing))
}

fn st<R>(f: impl FnOnce(&mut State) -> R) -> R {
    ST.with(|s| f(s.borrow_mut().as_mut().expect("state is set before the run loop")))
}

fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("main thread")
}

fn state_file() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(p) = std::env::var_os("LEDGE_STATE") {
        return p.into();
    }
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Library/Application Support/Ledge/state.json")
}

fn save() {
    let text = st(|s| {
        s.saved.pins = s.clips.pinned_text();
        serde_json::to_string_pretty(&s.saved).unwrap_or_default()
    });
    let p = state_file();
    let tmp = p.with_extension("tmp");
    let write = || -> std::io::Result<()> {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        std::fs::create_dir_all(p.parent().unwrap())?;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(text.as_bytes())?;
        std::fs::rename(&tmp, &p)
    };
    if let Err(e) = write() {
        eprintln!("ledge: could not save state: {e}");
    }
}

// ---------- geometry ----------

/// This dock's screen: (frame, menu bar height, notch width, notch height).
fn screen() -> (NSRect, f64, f64, f64) {
    SCREENS.with_borrow(|s| {
        s.iter().find(|s| s.id == HERE.get()).map_or((NSRect::ZERO, 24.0, 0.0, 0.0), |s| (s.frame, s.bar, s.notch, s.inset))
    })
}

fn main_dock() -> u32 {
    let want = st(|s| s.saved.prefs.main_screen.clone());
    SCREENS.with_borrow(|s| s.iter().find(|s| s.key == want).or(s.first()).map_or(0, |s| s.id))
}

/// Adds and removes docks to match the connected screens and the settings.
fn match_screens() {
    let now = screens::list(mtm());
    let changed = SCREENS.with_borrow(|s| *s != now);
    SCREENS.set(now.clone());
    let main = main_dock();
    let more = st(|s| s.saved.prefs.more_screens.clone());
    let want: Vec<u32> = now.iter().filter(|s| s.id == main || more.contains(&s.key)).map(|s| s.id).collect();
    for id in docks() {
        if !want.contains(&id) {
            at_dock(id, || {
                plugins::hide();
                release_key();
                OPEN.set(false);
                ELSEWHERE.set(None);
                CARRY.set(None);
                GRAB.set(None);
                ADJUST.set(false);
                GLIDE.set(None);
                INSIDE.set(false);
                TUCK.set(None);
            });
            let gone = UI.with_borrow_mut(|u| u.iter().position(|u| u.id == id).map(|i| u.remove(i)));
            if let Some(u) = gone {
                u.panel.orderOut(None);
                unsafe { u.web.configuration().userContentController().removeAllScriptMessageHandlers() };
                u.panel.close();
            }
        }
    }
    let have = docks();
    for s in now.iter().filter(|s| want.contains(&s.id) && !have.contains(&s.id)) {
        at_dock(s.id, || build(mtm(), s.scale));
    }
    if changed {
        each_dock(|| layout(false));
    }
    emit("screens", &json!(now.iter().map(|s| json!({"key": s.key, "name": s.name, "main": s.id == main, "on": want.contains(&s.id)})).collect::<Vec<_>>()));
}

fn mouse() -> NSPoint {
    FAKE_MOUSE.get().map_or_else(NSEvent::mouseLocation, |m| m.0)
}

fn button_down() -> bool {
    FAKE_MOUSE.get().map_or_else(|| NSEvent::pressedMouseButtons() != 0, |m| m.1)
}

/// Closed width and height for the current settings.
fn closed_size(p: &Prefs) -> (f64, f64) {
    let (_, bar, _, inset) = screen();
    let (w, h, auto_h) = if p.pill() { (p.pill_w, p.pill_h, 30.0) } else { (p.notch_w, p.notch_h, bar) };
    let (fit, least) = CLOSED_W.get();
    // Never shorter than a real notch it sits on.
    let low = if !p.pill() && p.x == 0.0 { inset } else { 0.0 };
    (if w > 0.0 { w.max(least) } else { fit }, if h > 0.0 { h.max(low) } else { auto_h })
}

/// Keeps something `w` wide, centred on `c`, on the screen.
fn on_screen(c: f64, w: f64, f: NSRect) -> f64 {
    let half = (w / 2.0 + 10.0).min(f.size.width / 2.0);
    c.clamp(f.origin.x + half, f.origin.x + f.size.width - half)
}

fn layout(animate: bool) {
    let (f, bar, real_notch, _) = screen();
    let prefs = st(|s| s.saved.prefs.clone());
    let (open, adjust, elsewhere) = (OPEN.get(), ADJUST.get(), ELSEWHERE.get());
    let notch = !prefs.pill() && elsewhere.is_none() && !LANDING.get();
    // Moved away from a real notch, it is drawn like any other.
    let real_notch = if prefs.x == 0.0 && notch { real_notch } else { 0.0 };
    let (cw, ch) = closed_size(&prefs);
    let (ow, oh) = OPEN_SIZE.get();
    let (x, down) = elsewhere.unwrap_or((prefs.x, if notch { 0.0 } else if prefs.pill() { prefs.pill_gap } else { 6.0 }));
    // Carried away from the top, the window goes along; the open dock moves up if it wouldn't fit.
    let closed_down = down.clamp(0.0, f.size.height - ch - 10.0);
    let open_down = if elsewhere.is_some() { closed_down.min((f.size.height - oh - 10.0).max(0.0)) } else { closed_down };
    let sunk = if elsewhere.is_some() { open_down } else { 0.0 };
    let gap = if open { open_down } else { closed_down } - sunk;

    // The closed shape goes where the user put it; the open one stays on screen; the window
    // follows, but keeps inside the screen so the open shape always fits in it.
    let middle = f.origin.x + f.size.width / 2.0;
    let closed_at = on_screen(middle + x, cw, f);
    let open_at = on_screen(closed_at, ow, f);
    let win_at = if f.size.width > shape::WIN_W {
        closed_at.clamp(f.origin.x + shape::WIN_W / 2.0, f.origin.x + f.size.width - shape::WIN_W / 2.0)
    } else {
        middle
    };
    let (w, h, at) = if open { (ow, oh, open_at) } else { (cw, ch, closed_at) };
    let s = shape::Shape {
        notch,
        w,
        h,
        gap,
        radius: if open { 34.0 } else if notch { (ch / 3.0).clamp(8.0, 18.0) } else { ch / 2.0 },
        off: at - win_at,
        bump: (0.0, 0.0),
    };
    let tucked = TUCK.get().filter(|_| !open);
    if tucked.is_some() {
        TUCK_AT.set((at - win_at, at, cw));
    }
    let shown = tucked.map_or(s, |t| t.shape());
    // Back out of the edge with a bounce.
    let pace = if tucked.is_some() { Some(TUCK_IN) } else if clock() - BACK.get() < 0.1 { Some((15.0, 0.58)) } else { None };
    let win = NSRect::new(
        NSPoint::new((win_at - shape::WIN_W / 2.0).round(), f.origin.y + f.size.height - shape::WIN_H + shape::OVER - sunk),
        NSSize::new(shape::WIN_W, shape::WIN_H),
    );
    let (o, size) = shape::rect(s);
    let area = NSRect::new(NSPoint::new(win.origin.x + o.x, win.origin.y + o.y), size);
    let (tray_at, tray_top) = (on_screen(closed_at, shape::TRAY.width, f) - win_at, shape::OVER + gap + ch + 12.0);
    AREA.set(if adjust {
        // Covers the shape, the tray and the space between.
        let l = area.origin.x.min(win.origin.x + shape::WIN_W / 2.0 + tray_at - shape::TRAY.width / 2.0);
        let r = (area.origin.x + size.width).max(win.origin.x + shape::WIN_W / 2.0 + tray_at + shape::TRAY.width / 2.0);
        let low = win.origin.y + shape::WIN_H - tray_top - shape::TRAY.height;
        NSRect::new(NSPoint::new(l, low), NSSize::new(r - l, area.origin.y + size.height - low))
    } else {
        area
    });
    move_window(win, animate && !calm());
    ui(|u| {
        u.layers.morph(shown, open, animate, calm(), pace);
        u.layers.tray(adjust.then_some((tray_at, tray_top)), calm());
    });
    emit_here("geom", &json!({
        "open": open, "tucked": tucked.is_some(), "shape": prefs.shape, "bar": ch, "head": if notch { bar } else { 30.0 }, "top": shape::OVER + gap, "closedW": cw, "notch": notch,
        "mx": closed_at - win_at, "ox": open_at - win_at, "x": closed_at - middle, "gap": gap, "away": elsewhere.is_some(),
        "adjust": adjust, "held": GRAB.get().is_some(), "tx": tray_at, "ty": tray_top,
        "hole": if notch { real_notch } else { 0.0 },
        "base": if prefs.pill() { 0.0 } else if real_notch > 0.0 { real_notch } else { FAKE_NOTCH },
    }));
    track();
}

/// Puts the window at `win`, sliding there if asked.
fn move_window(win: NSRect, animate: bool) {
    let Some(from) = ui(|u| u.panel.frame()) else { return };
    let to = win.origin;
    if !animate || from.size != win.size {
        GLIDE.set(None);
        if from.size != win.size {
            ui(|u| u.panel.setFrame_display(win, true));
        } else if from.origin != to {
            ui(|u| u.panel.setFrameOrigin(to));
        }
        return;
    }
    if GLIDE.get().map_or(from.origin, |g| g.2) == to {
        return;
    }
    let idle = GLIDE.replace(Some((clock(), from.origin, to))).is_none();
    if idle {
        every_frame(|| {
            let Some((t0, from, to)) = GLIDE.get() else { return false };
            let (t, zeta, omega) = (clock() - t0, 0.84f64, 13.0);
            let wd = omega * (1.0 - zeta * zeta).sqrt();
            let k = (-zeta * omega * t).exp() * ((wd * t).cos() + zeta * omega / wd * (wd * t).sin());
            let done = t > 0.9;
            let at = if done { to } else { NSPoint::new(to.x + (from.x - to.x) * k, to.y + (from.y - to.y) * k) };
            ui(|u| u.panel.setFrameOrigin(at));
            if done {
                GLIDE.set(None);
            }
            !done
        });
    }
}

fn clock() -> f64 {
    NSProcessInfo::processInfo().systemUptime()
}

/// Runs `f` about 240 times a second until it returns false.
fn every_frame(f: impl Fn() -> bool + 'static) {
    let here = HERE.get();
    let block = RcBlock::new(move |t: std::ptr::NonNull<NSTimer>| {
        if !at_dock(here, &f) {
            unsafe { t.as_ref() }.invalidate();
        }
    });
    unsafe {
        let t = NSTimer::timerWithTimeInterval_repeats_block(1.0 / 240.0, true, &block);
        NSRunLoop::currentRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes);
    }
}

// ---------- carrying the dock ----------

fn haptic() {
    NSHapticFeedbackManager::defaultPerformer()
        .performFeedbackPattern_performanceTime(NSHapticFeedbackPattern::Alignment, NSHapticFeedbackPerformanceTime::Now);
}

/// The pointer went down on the dock. A pill comes along as soon as it is dragged; a notch
/// has to be held for a moment first, then pulses and lets go of the screen's edge.
fn hold() {
    if ADJUST.get() || CARRY.get().is_some() {
        return;
    }
    let area = AREA.get();
    let (f, ..) = screen();
    let start = (
        area.origin.x + area.size.width / 2.0 - f.origin.x - f.size.width / 2.0,
        f.origin.y + f.size.height - area.origin.y - area.size.height,
    );
    CARRY.set(Some(Carry { since: clock(), from: mouse(), lifted: false, start, now: start }));
    every_frame(|| {
        let Some(mut c) = CARRY.get() else { return false };
        let (m, held) = (mouse(), button_down());
        let (dx, dy) = (m.x - c.from.x, c.from.y - m.y);
        if !c.lifted {
            let loose = ELSEWHERE.get().is_some() || st(|s| s.saved.prefs.pill());
            let moved = dx.hypot(dy);
            if !held || (!loose && moved > 12.0) {
                CARRY.set(None);
                return false;
            }
            if !(loose && moved > 5.0) && clock() - c.since < 0.5 {
                return true;
            }
            c.lifted = true;
            c.from = m;
            CARRY.set(Some(c));
            LANDING.set(false);
            ELSEWHERE.set(Some(c.start));
            haptic();
            layout(!loose);
            ui(|u| u.layers.pulse());
            return true;
        }
        let to = (c.start.0 + dx, (c.start.1 + dy).max(0.0));
        let mut rest = true;
        for (now, to) in [(&mut c.now.0, to.0), (&mut c.now.1, to.1)] {
            if (to - *now).abs() < 0.5 {
                *now = to;
            } else {
                *now += (to - *now) * 0.35;
                rest = false;
            }
        }
        ELSEWHERE.set(Some(c.now));
        let end = !held && rest;
        CARRY.set(if end { None } else { Some(c) });
        layout(false);
        if end {
            CARRIED.set(clock());
            UNUSED.set(clock());
            // Dropped close to home, it goes the rest of the way itself.
            let p = st(|s| s.saved.prefs.clone());
            let up = if p.pill() { p.pill_gap } else { 0.0 };
            if (c.now.0 - p.x).abs() < 40.0 && (c.now.1 - up).abs() < 24.0 {
                go_home();
            }
        }
        !end
    });
}

fn go_home() {
    if ELSEWHERE.replace(None).is_none() {
        return;
    }
    CARRY.set(None);
    if !st(|s| s.saved.prefs.pill()) && !calm() {
        LANDING.set(true);
        later(300, || {
            if LANDING.replace(false) {
                layout(true);
            }
        });
    }
    settle();
}

// ---------- hiding in the screen's edge ----------

/// The dock while hidden. It takes no clicks, and only a pointer near its place makes it stir.
#[derive(Clone, Copy)]
struct Tuck {
    since: f64,
    /// The pointer has been away since it was hidden, so its return means something.
    armed: bool,
    /// Since when the pointer has been at the very edge.
    touched: Option<f64>,
    /// What shows: a strip this high, and a bump under the pointer.
    strip: f64,
    bump: (f64, f64),
    moved: f64,
}

/// Springs for sliding in, following the pointer, and swelling before it pops out.
const TUCK_IN: (f64, f64) = (13.0, 0.95);
const TUCK_STIR: (f64, f64) = (16.0, 0.9);
const TUCK_SWELL: (f64, f64) = (6.0, 0.95);
/// How near the top the pointer has to be before anything shows.
const NEAR: f64 = 44.0;
/// How long it swells under a pointer at the edge, in milliseconds.
const DWELL: u64 = 520;

impl Tuck {
    fn shape(&self) -> shape::Shape {
        let (off, _, w) = TUCK_AT.get();
        shape::Shape { notch: true, w, h: self.strip, gap: 0.0, radius: self.strip / 2.0, off, bump: (self.bump.0, off + self.bump.1) }
    }

    fn show(self, pace: (f64, f64)) {
        TUCK.set(Some(self));
        ui(|u| u.layers.morph(self.shape(), false, true, calm(), Some(pace)));
    }
}

/// Slides into the screen's edge. A strip stays for a moment to show where it went, then goes too.
fn tuck() {
    if ADJUST.get() {
        return;
    }
    let since = clock();
    ELSEWHERE.set(None);
    CARRY.set(None);
    LANDING.set(false);
    PINNED.set(false);
    INSIDE.set(false);
    ui(|u| u.panel.setIgnoresMouseEvents(true));
    TUCK.set(Some(Tuck { since, armed: false, touched: None, strip: 5.0, bump: (0.0, 0.0), moved: since }));
    if OPEN.get() { close() } else { layout(true) }
    let step = move |ms: u64, strip: f64, bump: f64, pace: (f64, f64)| {
        later(ms, move || {
            // Only if nothing else has happened to it.
            if let Some(t) = TUCK.get().filter(|t| t.since == since && t.moved == since) {
                Tuck { strip, bump: (bump, 0.0), ..t }.show(pace);
            }
        });
    };
    if !calm() {
        step(700, 4.0, 5.0, (9.0, 0.9));
    }
    step(1300, 0.0, 0.0, (7.0, 0.98));
}

/// Follows the pointer while hidden: nearer makes it show more, and staying at the edge brings it back.
fn stir(mut t: Tuck) {
    let ((_, middle, w), (f, ..), p, now) = (TUCK_AT.get(), screen(), mouse(), clock());
    let depth = f.origin.y + f.size.height - p.y;
    let near = (p.x - middle).abs() < w / 2.0 + 20.0 && (-2.0..NEAR).contains(&depth);
    if !near {
        if !t.armed || t.bump.0 > 0.0 && t.moved != t.since {
            t.armed = true;
            t.touched = None;
            if t.moved != t.since {
                (t.strip, t.bump.0) = (0.0, 0.0);
                return t.show((9.0, 0.95));
            }
            TUCK.set(Some(t));
        }
        return;
    }
    if !t.armed {
        return;
    }
    let at = (p.x - middle).clamp(-w * 0.3, w * 0.3);
    let edge = depth <= if t.touched.is_some() { 12.0 } else { 4.0 };
    let (strip, bump) = if edge { (3.0, 14.0) } else { (0.0, 1.0 + 5.0 * (1.0 - depth / NEAR)) };
    let begins = edge && t.touched.is_none();
    let same = (strip - t.strip).abs() < 0.3 && (bump - t.bump.0).abs() < 0.4 && (at - t.bump.1).abs() < 5.0;
    if !begins && edge == t.touched.is_some() && (same || now - t.moved < 0.014) {
        return;
    }
    t.touched = if edge { t.touched.or(Some(now)) } else { None };
    (t.strip, t.bump, t.moved) = (strip, (bump, at), now);
    t.show(if edge { TUCK_SWELL } else { TUCK_STIR });
    if begins {
        later(DWELL, move || {
            if TUCK.get().is_some_and(|t| t.touched == Some(now)) {
                untuck();
            }
        });
    }
}

/// Pops back out as the ordinary closed dock.
fn untuck() {
    if TUCK.replace(None).is_some() {
        BACK.set(clock());
        haptic();
        layout(true);
    }
}

// ---------- adjust mode: move and resize the closed dock directly ----------

fn adjust(on: bool) {
    if ADJUST.replace(on) == on {
        return;
    }
    GRAB.set(None);
    if on {
        TUCK.set(None);
        ELSEWHERE.set(None);
        CARRY.set(None);
        PINNED.set(false);
        STICKY.set(false);
        emit_here("pin", &json!(false));
        OPEN.set(false);
        note_open();
        take_key(); // for the arrow keys and Esc
    } else {
        release_key();
        save();
        emit("prefs", &st(|s| json!(s.saved.prefs)));
    }
    layout(true);
}

/// x, gap, w and h as they are on screen.
fn place() -> [f64; 4] {
    let p = st(|s| s.saved.prefs.clone());
    let (f, ..) = screen();
    let (w, h) = closed_size(&p);
    let middle = f.origin.x + f.size.width / 2.0;
    [on_screen(middle + p.x, w, f) - middle, p.pill_gap, w, h]
}

fn set_place(part: Part, v: [f64; 4]) {
    st(|s| {
        let p = &mut s.saved.prefs;
        match (part, p.pill()) {
            (Part::Body, pill) => {
                p.x = v[0];
                if pill {
                    p.pill_gap = v[1];
                }
            }
            (Part::Bottom, true) => p.pill_h = v[3],
            (Part::Bottom, false) => p.notch_h = v[3],
            (_, true) => p.pill_w = v[2],
            (_, false) => p.notch_w = v[2],
        }
        p.tidy();
    });
}

fn grab(part: Part) {
    let start = place();
    let busy = GRAB.replace(Some(Grab { part, from: mouse(), start, now: start, centred: start[0] == 0.0 })).is_some();
    if busy {
        return;
    }
    every_frame(|| {
        let Some(mut g) = GRAB.get() else { return false };
        let (m, held) = (mouse(), button_down());
        let (dx, dy) = (m.x - g.from.x, g.from.y - m.y);
        let mut to = g.start;
        match g.part {
            Part::Body => {
                to[0] += dx;
                to[1] = (to[1] + dy).clamp(0.0, MAX_GAP);
                // Settles into the middle of the screen.
                let centred = to[0].abs() < 12.0;
                if centred {
                    to[0] = 0.0;
                }
                if centred && !g.centred {
                    haptic();
                }
                g.centred = centred;
            }
            // Grows from the middle, so both sides move.
            Part::Left => to[2] = (to[2] - 2.0 * dx).clamp(CLOSED_W.get().1, MAX_W),
            Part::Right => to[2] = (to[2] + 2.0 * dx).clamp(CLOSED_W.get().1, MAX_W),
            Part::Bottom => to[3] = (to[3] + dy).clamp(HEIGHTS.0, HEIGHTS.1),
        }
        // Trails the hand very slightly, which hides jitter and softens the snap.
        let mut rest = true;
        for i in 0..4 {
            let gap = to[i] - g.now[i];
            if gap.abs() < 0.5 {
                g.now[i] = to[i];
            } else {
                g.now[i] += gap * 0.3;
                rest = false;
            }
        }
        let before = place();
        set_place(g.part, g.now);
        let end = !held && rest;
        GRAB.set(if end { None } else { Some(g) });
        if end || before != place() {
            each_dock(|| layout(false));
        }
        if end {
            save();
        }
        !end
    });
}

fn nudge(m: &Value) {
    let d = |k: &str| m[k].as_f64().unwrap_or(0.0);
    let mut v = place();
    for (i, k) in ["x", "y", "w", "h"].iter().enumerate() {
        v[i] += d(k);
    }
    v[2] = v[2].clamp(CLOSED_W.get().1, MAX_W);
    v[3] = v[3].clamp(HEIGHTS.0, HEIGHTS.1);
    set_place(if d("w") != 0.0 { Part::Right } else if d("h") != 0.0 { Part::Bottom } else { Part::Body }, v);
    each_dock(|| layout(true));
}

fn show_corners() {
    corners::update(st(|s| if s.saved.prefs.corners { s.saved.prefs.corner_radius } else { 0.0 }));
}

/// Applies settings that live outside the web UI.
fn apply_prefs() {
    show_corners();
    let p = st(|s| {
        s.clips.record = s.saved.prefs.record_clips;
        s.clips.max = s.saved.prefs.max_clips;
        s.saved.prefs.clone()
    });
    if let Some(s) = NSSound::soundNamed(&NSString::from_str(&p.sound)) {
        s.setLoops(true);
        if let Some(old) = SOUND.replace(Some(s)) {
            old.stop();
        }
    }
    update::DAILY.store(p.updates, std::sync::atomic::Ordering::Relaxed);
    each_dock(|| dress(&p));
}

fn dress(p: &Prefs) {
    ui(|u| {
        let mut b = NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle;
        if p.over_fullscreen {
            b |= NSWindowCollectionBehavior::FullScreenAuxiliary;
        } else {
            b |= NSWindowCollectionBehavior::FullScreenNone;
        }
        u.panel.setCollectionBehavior(b);
    });
}

fn set_prefs(v: Value) {
    let Ok(mut p) = serde_json::from_value::<Prefs>(v) else { return };
    p.tidy();
    let old = st(|s| std::mem::replace(&mut s.saved.prefs, p.clone()));
    apply_prefs();
    if old.sound != p.sound {
        // Play the new sound once as a preview.
        sound(true);
        later(900, || {
            if !ringing() {
                sound(false);
            }
        });
    }
    save();
    emit("prefs", &json!(p));
    let place = |p: &Prefs| (p.shape.clone(), [p.x, p.pill_gap, p.notch_w, p.notch_h, p.pill_w, p.pill_h, p.scale]);
    if place(&old) != place(&p) {
        each_dock(settle);
    }
    if old.main_screen != p.main_screen || old.more_screens != p.more_screens {
        match_screens();
    }
}

/// Moves to a new place. The dock may leave the pointer behind, so it stays open for a moment.
fn settle() {
    if OPEN.get() {
        STICKY.set(true);
        later(2500, || STICKY.set(ringing() && HERE.get() == main_dock()));
    }
    layout(true);
}

fn calm() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

fn pointer_inside() -> bool {
    let (p, f) = (mouse(), AREA.get());
    let top = f.origin.y + f.size.height;
    let (s, ..) = screen();
    // Open-ended above when near the top, so the very top row of pixels counts.
    (p.y <= top + 4.0 || top > s.origin.y + s.size.height - 16.0)
        && p.x >= f.origin.x - 4.0 && p.x <= f.origin.x + f.size.width + 4.0 && p.y >= f.origin.y - 4.0
}

/// The window is much larger than the shape, so it only accepts the mouse while the
/// pointer is over the shape. Everywhere else, clicks go to the app below.
fn track() {
    if let Some(t) = TUCK.get().filter(|_| !OPEN.get()) {
        return stir(t);
    }
    let inside = pointer_inside() || GRAB.get().is_some() || CARRY.get().is_some_and(|c| c.lifted);
    if INSIDE.get() && !inside {
        LEFT.set(Some(std::time::Instant::now()));
    }
    if INSIDE.replace(inside) == inside {
        return;
    }
    let swell = inside && !ADJUST.get() && !calm() && st(|s| s.saved.prefs.ripple);
    ui(|u| {
        u.panel.setIgnoresMouseEvents(!inside);
        if swell {
            let (p, o) = (mouse(), u.panel.frame().origin);
            u.layers.swell(NSPoint::new(p.x - o.x, p.y - o.y), if OPEN.get() { 6.0 } else { 7.0 });
        }
    });
    if inside && !OPEN.get() && !ADJUST.get() && st(|s| s.saved.prefs.open_on != "click") && !button_down() {
        // A short dwell, so passing over the menu bar doesn't open it. Longer when it has only just come back.
        later(if clock() - BACK.get() < 0.5 { 800 } else { 140 }, || {
            if TUCK.get().is_none() && pointer_inside() && !ADJUST.get() && !button_down() && CARRY.get().is_none() {
                open(None)
            }
        });
    }
}

/// Follows the pointer while a button is held: a file dragged from another app may not
/// send us mouse events, and the window must already accept the mouse when it arrives.
fn watch_drag() {
    if WATCHING.replace(true) {
        return;
    }
    let block = RcBlock::new(|t: std::ptr::NonNull<NSTimer>| {
        each_dock(track);
        if !button_down() {
            WATCHING.set(false);
            unsafe { t.as_ref() }.invalidate();
        }
    });
    unsafe {
        let t = NSTimer::timerWithTimeInterval_repeats_block(0.03, true, &block);
        NSRunLoop::currentRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes);
    }
}

fn watch_pointer() {
    let mask = NSEventMask::MouseMoved | NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseDown;
    let seen = |e: &NSEvent| {
        each_dock(track);
        if e.r#type() == NSEventType::LeftMouseDown {
            let (at, all) = (NSEvent::mouseLocation(), NSScreen::screens(mtm()));
            PRESSED.set((at.x, all.firstObject().map_or(0.0, |s| s.frame().size.height) - at.y));
            watch_drag();
        }
    };
    let global = RcBlock::new(move |e: std::ptr::NonNull<NSEvent>| seen(unsafe { e.as_ref() }));
    let local = RcBlock::new(move |e: std::ptr::NonNull<NSEvent>| {
        seen(unsafe { e.as_ref() });
        e.as_ptr()
    });
    // Both monitors live as long as the app.
    std::mem::forget(NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &global));
    std::mem::forget(unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &local) });
}

/// Stats are only gathered while some dock is open.
fn note_open() {
    sys::OPEN.store(docks().into_iter().any(|d| at_dock(d, || OPEN.get())), Ordering::Relaxed);
}

fn open(tab: Option<&str>) {
    AWAY.set(0);
    if ADJUST.replace(false) {
        GRAB.set(None);
        release_key();
        save();
    }
    if let Some(t) = tab {
        emit_here("tab", &json!(t));
    }
    if OPEN.replace(true) {
        return;
    }
    TUCK.set(None);
    tell_front();
    note_open();
    layout(true);
    // Keep the main thread free until the shape has settled.
    later(350, || {
        emit_shelf(); // files may have moved since last time
        sys::send_volume();
        sys::send_events();
    });
}

/// Tells the dock which app is in front, so that app's plugin can come forward. Only while it is open.
fn tell_front() {
    let now = apps::front();
    if FRONT.replace(now) != now {
        emit_here("front", &json!(now));
    }
}

fn close() {
    STICKY.set(false);
    release_key();
    if OPEN.replace(false) {
        note_open();
        layout(true);
        // Gone as soon as it has faded out.
        later(300, || {
            if !OPEN.get() {
                plugins::hide();
            }
        });
    }
}

fn take_key() {
    ALLOW_KEY.set(true);
    ui(|u| {
        u.panel.makeKeyWindow();
        u.panel.makeFirstResponder(Some(&u.web));
    });
}

/// Hands keyboard focus back to whichever app had it.
fn release_key() {
    ALLOW_KEY.set(false);
    ui(|u| {
        if u.panel.isKeyWindow() {
            u.panel.orderOut(None);
            u.panel.orderFrontRegardless();
        }
    });
}

// ---------- shelf ----------

fn emit_shelf() {
    let paths = st(|s| s.saved.shelf.clone());
    let v: Vec<Value> = paths
        .iter()
        .map(|p| {
            let md = std::fs::metadata(p).ok();
            json!({
                "path": p,
                "name": p.rsplit('/').next().unwrap_or(p),
                "size": md.as_ref().filter(|m| m.is_file()).map(|m| m.len()),
                "missing": md.is_none(),
                "icon": md.and_then(|m| {
                    let at = m.modified().ok();
                    ICONS.with_borrow_mut(|c| {
                        let e = c.entry(p.clone()).or_insert_with(|| (at, img::thumb_from_file(p, 128.0)));
                        if e.0 != at {
                            *e = (at, img::thumb_from_file(p, 128.0));
                        }
                        e.1.clone()
                    })
                }),
            })
        })
        .collect();
    emit("shelf", &json!(v));
}

fn shelve(paths: Vec<String>) {
    st(|s| {
        for p in paths {
            if !s.saved.shelf.contains(&p) {
                s.saved.shelf.push(p);
            }
        }
    });
    save();
    emit_shelf();
}

fn unshelve(gone: impl Fn(&String) -> bool) {
    st(|s| s.saved.shelf.retain(|p| !gone(p)));
    save();
    emit_shelf();
}

/// Things Ledge had to make a file for: clips and devices from Live, and pictures dragged off the
/// clipboard. A timeline points at the file, so it stays here until it is removed from the shelf.
fn held_dir() -> PathBuf {
    state_file().with_file_name("Held")
}

/// Taking something off the shelf bins the file only if Ledge made it.
fn discard(gone: impl Fn(&String) -> bool) {
    let dir = held_dir();
    let ours: Vec<String> = st(|s| s.saved.shelf.iter().filter(|p| gone(p) && std::path::Path::new(p).starts_with(&dir)).cloned().collect());
    for u in urls(&ours) {
        let _ = NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&u, None);
    }
    unshelve(gone);
}

/// Asks Live for what was just dropped. It has to finish its drag first.
pub fn hold_from_live(what: ableton::Held) {
    if !plugins::works_with("ableton") {
        return emit_here("toast", &json!("Get the Ableton Live plugin in Settings first"));
    }
    if what == ableton::Held::Device && !ableton::allowed() {
        emit_here("toast", &json!("Allow Ledge under Accessibility, then drag it here again"));
        std::thread::spawn(ableton::allow);
        return;
    }
    let (at, here, dir) = (PRESSED.get(), HERE.get(), held_dir());
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let got = match what {
            ableton::Held::Clip => ableton::clips(&dir),
            ableton::Held::Device => ableton::device(at, &dir).map(|p| vec![p]),
        };
        on_main(move || {
            at_dock(here, || match got {
                Ok(files) => shelve(files.iter().map(|p| p.to_string_lossy().into_owned()).collect()),
                Err(why) => emit_here("toast", &json!(why)),
            })
        });
    });
}

fn urls(paths: &[String]) -> Vec<Retained<NSURL>> {
    paths.iter().filter(|p| std::path::Path::new(p).exists()).map(|p| NSURL::fileURLWithPath(&NSString::from_str(p))).collect()
}

fn drag_out(paths: Vec<String>) {
    let urls = urls(&paths);
    let icon = |u: &NSURL| NSWorkspace::sharedWorkspace().iconForFile(&u.path().unwrap_or_default());
    let items = urls.iter().map(|u| (ProtocolObject::from_retained(u.clone()), icon(u))).collect();
    DRAGGING.set(paths);
    begin_drag(items);
}

/// Drags something out of the clipboard list, which keeps it.
fn drag_clip(id: u64) {
    let dir = held_dir();
    match st(|s| s.clips.items.iter().find(|c| c.id == id).and_then(|c| c.to_drag(&dir))) {
        Some(clip::Drag::Files(paths)) => {
            drag_out(paths);
            DRAGGING.take();
        }
        Some(clip::Drag::Text(s)) => {
            #[allow(deprecated)]
            let icon = NSWorkspace::sharedWorkspace().iconForFileType(ns_string!("txt"));
            begin_drag(vec![(ProtocolObject::from_retained(NSString::from_str(&s)), icon)]);
        }
        None => emit_here("toast", &json!("That can’t be dragged")),
    }
}

fn begin_drag(items: Vec<(Retained<ProtocolObject<dyn NSPasteboardWriting>>, Retained<NSImage>)>) {
    if items.is_empty() {
        return;
    }
    ui(|u| {
        let at = u.panel.mouseLocationOutsideOfEventStream();
        let Some(ev) = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            NSEventType::LeftMouseDragged, at, NSEventModifierFlags::empty(), NSProcessInfo::processInfo().systemUptime(),
            u.panel.windowNumber(), None, 0, 1, 1.0,
        ) else { return };
        let p = u.web.convertPoint_fromView(at, None);
        let items: Vec<_> = items
            .iter()
            .enumerate()
            .map(|(i, (what, icon))| {
                let it = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), what);
                let o = i.min(6) as f64 * 5.0;
                unsafe { it.setDraggingFrame_contents(NSRect::new(NSPoint::new(p.x - 24.0 + o, p.y - 24.0 + o), NSSize::new(48.0, 48.0)), Some(icon)) };
                it
            })
            .collect();
        u.web.beginDraggingSessionWithItems_event_source(&NSArray::from_retained_slice(&items), &ev, ProtocolObject::from_ref(&*u.drag));
    });
}

// ---------- timers ----------

fn emit_timers() {
    emit("timers", &st(|s| json!(s.saved.timers)));
}

fn timers_changed() {
    let ringing = st(|s| {
        s.saved.timers.sort_by_key(|t| t.fire_at);
        s.saved.timers.iter().any(|t| t.ringing)
    });
    if !ringing {
        each_dock(|| STICKY.set(false));
        sound(false);
    }
    save();
    emit_timers();
}

fn add_timer(m: &Value) {
    let now = timers::now();
    let label = m["label"].as_str().unwrap_or("").chars().take(80).collect();
    let at = m["at"].as_str().map(String::from);
    let total = m["ms"].as_i64().unwrap_or(0).clamp(0, 7 * 86_400_000);
    let fire_at = match &at {
        Some(a) => timers::next_at(a, now),
        None => (total > 0).then_some(now + total),
    };
    let Some(fire_at) = fire_at else { return };
    st(|s| {
        s.next_id += 1;
        s.saved.timers.push(Timer {
            id: s.next_id, alarm: at.is_some(), label, fire_at, total, paused: None, at,
            daily: m["daily"].as_bool().unwrap_or(false), ringing: false,
            pomo: None,
        });
    });
    timers_changed();
}

fn pomo_minutes(p: &Prefs, step: u32) -> i64 {
    match step % 8 {
        7 => p.long_rest,
        s if s % 2 == 1 => p.rest,
        _ => p.focus,
    }
}

fn start_pomo() {
    let now = timers::now();
    st(|s| {
        let total = pomo_minutes(&s.saved.prefs, 0) * 60_000;
        s.next_id += 1;
        s.saved.timers.retain(|t| t.pomo.is_none()); // one at a time
        s.saved.timers.push(Timer {
            id: s.next_id, alarm: false, label: String::new(), fire_at: now + total, total, paused: None,
            at: None, daily: false, ringing: false, pomo: Some(0),
        });
    });
    timers_changed();
}

fn edit_timer(id: u64, f: impl FnOnce(&mut Timer) -> bool) {
    st(|s| {
        if let Some(i) = s.saved.timers.iter().position(|t| t.id == id) {
            if !f(&mut s.saved.timers[i]) {
                s.saved.timers.remove(i);
            }
        }
    });
    timers_changed();
}

// ---------- main loop ----------

fn tick() {
    if st(|s| s.clips.poll()) {
        emit("clips", &st(|s| s.clips.json()));
    }

    let now = timers::now();
    let (fired, loud) = st(|s| {
        let fired = s.saved.timers.iter_mut().fold(false, |a, t| t.check(now) || a);
        let ringing = s.saved.timers.iter().any(|t| t.ringing);
        s.ring_ticks = if fired || !ringing { 0 } else { s.ring_ticks + 1 };
        (fired, ringing)
    });
    if fired {
        // With auto-start on, a pomodoro rolls into its next step after one chime.
        let still = st(|s| {
            let p = s.saved.prefs.clone();
            if p.pomo_auto {
                s.saved.timers.iter_mut().filter(|t| t.ringing && t.pomo.is_some()).for_each(|t| t.next_step(now, |step| pomo_minutes(&p, step)));
            }
            s.saved.timers.iter().any(|t| t.ringing)
        });
        timers_changed();
        sound(true);
        at_dock(main_dock(), || {
            open(Some("time"));
            STICKY.set(true);
            if !still {
                later(3000, || {
                    if !ringing() {
                        STICKY.set(false);
                        sound(false);
                    }
                });
            }
        });
    }
    // Stop the noise after a minute; the dock stays open.
    if loud && st(|s| s.ring_ticks) == 150 {
        sound(false);
    }

    // Displays come and go.
    show_corners();
    let now = screens::list(mtm());
    if SCREENS.with_borrow(|s| *s != now) {
        match_screens();
    }
    plugins::sync_lights();
    each_dock(tend);
}

/// The part of a tick that each dock does for itself.
fn tend() {
    track();

    // A carried dock flies home once nobody is using it.
    if OPEN.get() || CARRY.get().is_some() || pointer_inside() {
        UNUSED.set(clock());
    } else if ELSEWHERE.get().is_some() {
        let wait = st(|s| s.saved.prefs.home_after);
        if wait > 0.0 && clock() - UNUSED.get() >= wait {
            go_home();
        }
    }

    if OPEN.get() {
        tell_front();
        let keyed = ui(|u| u.panel.isKeyWindow()).unwrap_or(false);
        if pointer_inside() || CARRY.get().is_some() || STICKY.get() || PINNED.get() || keyed {
            AWAY.set(0);
        } else {
            AWAY.set(AWAY.get() + 1);
            if AWAY.get() >= 2 {
                close();
            }
        }
    }
}

/// Whether the user dismissed this calendar event from the dock.
pub fn hidden_events() -> Vec<String> {
    st(|s| s.saved.hidden.iter().map(|h| h.0.clone()).collect())
}

/// The shortcut goes to the dock on the pointer's screen, or else the main one.
fn hotkey() {
    let m = mouse();
    let near = SCREENS.with_borrow(|s| {
        s.iter().find(|s| m.x >= s.frame.origin.x && m.x < s.frame.origin.x + s.frame.size.width && m.y >= s.frame.origin.y && m.y <= s.frame.origin.y + s.frame.size.height).map(|s| s.id)
    });
    at_dock(near.filter(|d| docks().contains(d)).unwrap_or_else(main_dock), toggle);
}

fn toggle() {
    if ADJUST.get() {
        adjust(false);
    } else if OPEN.get() {
        PINNED.set(false);
        emit_here("pin", &json!(false));
        close();
    } else {
        open(None);
        take_key(); // being key keeps it open until focus moves elsewhere
    }
}

pub fn quit() {
    sys::set_awake(false);
    lights::quit();
    NSApplication::sharedApplication(mtm()).terminate(None);
}

fn login_enabled() -> bool {
    unsafe { SMAppService::mainAppService().status() == SMAppServiceStatus::Enabled }
}

fn on_message(m: Value) {
    let id = m["id"].as_u64().unwrap_or(0);
    let arg = m["v"].as_str().unwrap_or("");
    let on = m["v"].as_bool().unwrap_or(false);
    match m["t"].as_str().unwrap_or("") {
        "ready" => {
            emit_here("symbols", &img::symbols());
            emit_here("prefs", &st(|s| json!(s.saved.prefs)));
            layout(false);
            LAST.with_borrow(|l| l.iter().for_each(|(k, v)| emit_here(k, v)));
            match_screens();
            plugins::tell();
            emit_shelf();
            emit_timers();
            emit("clips", &st(|s| s.clips.json()));
            emit("login", &json!(login_enabled()));
        }
        "closedWidth" => {
            let n = |k: &str| m[k].as_f64().unwrap_or(FAKE_NOTCH).clamp(60.0, MAX_W).round();
            let w = (n("v"), n("min"));
            if CLOSED_W.replace(w) != w && !OPEN.get() {
                layout(GRAB.get().is_none());
            }
        }
        "openSize" => {
            let n = |k: &str, d: f64, hi: f64| m[k].as_f64().unwrap_or(d).clamp(120.0, hi).round();
            let v = (n("w", 620.0, 1040.0), n("h", 200.0, 740.0));
            if OPEN_SIZE.replace(v) != v && OPEN.get() {
                layout(true);
            }
        }
        "prefs" => set_prefs(m["v"].clone()),
        "adjust" => adjust(on),
        "grab" if ADJUST.get() => grab(match arg {
            "left" => Part::Left,
            "right" => Part::Right,
            "bottom" => Part::Bottom,
            _ => Part::Body,
        }),
        "grab" => {}
        "nudge" => nudge(&m),
        // Live preview while the slider moves; saved when it is let go.
        "cornerRadius" => {
            st(|s| {
                s.saved.prefs.corner_radius = m["v"].as_f64().unwrap_or(20.0);
                s.saved.prefs.tidy();
            });
            show_corners();
        }
        "resetPlace" => {
            let mut p = st(|s| s.saved.prefs.clone());
            p.reset_place();
            set_prefs(json!(p));
        }
        "hold" => hold(),
        "home" => go_home(),
        "tuck" => tuck(),
        // Letting go after carrying it also counts as a click; that one is ignored.
        "open" if CARRY.get().is_some_and(|c| c.lifted) || clock() - CARRIED.get() < 0.4 => {}
        "open" => open(None),
        "close" => {
            PINNED.set(false);
            close()
        }
        "pin" => PINNED.set(on),
        "key" => take_key(),

        "media" => media::command(m["v"].as_i64().unwrap_or(2)),
        "seek" => media::seek(m["v"].as_f64().unwrap_or(0.0)),
        "player" => sys::run(Command::new("/usr/bin/open").args(["-b", arg])),

        "clipCopy" => {
            st(|s| s.clips.copy(id));
            emit("clips", &st(|s| s.clips.json()));
        }
        "clipDrag" => drag_clip(id),
        "clipFull" => st(|s| s.clips.send_full(id)),
        "clipPin" | "clipDel" | "clipClear" => {
            let t = m["t"].as_str().unwrap_or("");
            st(|s| match t {
                "clipPin" => s.clips.items.iter_mut().filter(|c| c.id == id).for_each(|c| c.pinned = !c.pinned),
                "clipDel" => s.clips.items.retain(|c| c.id != id),
                _ => s.clips.items.retain(|c| c.pinned),
            });
            save();
            emit("clips", &st(|s| s.clips.json()));
        }

        "timerAdd" => add_timer(&m),
        "pomoStart" => start_pomo(),
        "pomoNext" => {
            let p = st(|s| s.saved.prefs.clone());
            edit_timer(id, |t| {
                t.next_step(timers::now(), |step| pomo_minutes(&p, step));
                true
            })
        }
        "timerDel" => edit_timer(id, |_| false),
        "timerPause" => edit_timer(id, |t| {
            t.toggle_pause(timers::now());
            true
        }),
        "timerDone" => edit_timer(id, |t| t.dismiss(timers::now())),
        "timerSnooze" => edit_timer(id, |t| {
            t.ringing = false;
            t.fire_at = timers::now() + 5 * 60_000;
            true
        }),

        "shelfDrag" => {
            let all = st(|s| s.saved.shelf.clone());
            drag_out(if arg.is_empty() { all } else { vec![arg.into()] })
        }
        "shelfOpen" => sys::run(Command::new("/usr/bin/open").arg("--").arg(arg)),
        "shelfReveal" => {
            NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&urls(&[arg.into()])))
        }
        "shelfDel" => discard(|p| p == arg),
        "shelfClear" => discard(|_| true),
        "airdrop" => unsafe {
            let items: Vec<Retained<AnyObject>> = urls(&st(|s| s.saved.shelf.clone())).into_iter().map(|u| Retained::cast_unchecked(u)).collect();
            if let Some(s) = NSSharingService::sharingServiceNamed(NSSharingServiceNameSendViaAirDrop) {
                #[allow(deprecated)]
                NSApplication::sharedApplication(mtm()).activateIgnoringOtherApps(true);
                s.performWithItems(&NSArray::from_retained_slice(&items));
            }
        },

        "volume" => sys::set_volume(m["v"].as_i64().unwrap_or(0)),
        "mute" => sys::set_muted(on),
        "awake" => sys::set_awake(on),
        "dark" => sys::toggle_dark(),
        "sleep" => sys::run(Command::new("/usr/bin/pmset").arg("displaysleepnow")),
        "shot" => {
            // Goes to the clipboard, so it also lands in Clips.
            close();
            later(350, || sys::run(Command::new("/usr/sbin/screencapture").arg("-ic")));
        }
        "color" => {
            close();
            let done = RcBlock::new(|c: *mut NSColor| {
                let Some(c) = unsafe { c.as_ref() }.and_then(|c| c.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())) else { return };
                let b = |v: f64| (v * 255.0).round().clamp(0.0, 255.0) as u8;
                let hex = format!("#{:02X}{:02X}{:02X}", b(c.redComponent()), b(c.greenComponent()), b(c.blueComponent()));
                let pb = NSPasteboard::generalPasteboard();
                pb.clearContents();
                pb.setString_forType(&NSString::from_str(&hex), unsafe { NSPasteboardTypeString });
            });
            unsafe { NSColorSampler::new().showSamplerWithSelectionHandler(&done) };
        }
        "calendar" => sys::ask_events(),
        "eventHide" => {
            let now = timers::now();
            st(|s| {
                s.saved.hidden.retain(|h| h.1 > now);
                s.saved.hidden.push((arg.into(), m["end"].as_i64().unwrap_or(now)));
            });
            save();
            sys::send_events();
        }
        "eventsUnhide" => {
            st(|s| s.saved.hidden.clear());
            save();
            sys::send_events();
        }
        "live" => emit("live", &if plugins::works_with("ableton") { ableton::state() } else { json!({}) }),
        // Asked only while the Live tab is on show. One question at a time, so a busy Live isn't flooded.
        "liveDo" => {
            static ASKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            use std::sync::atomic::Ordering::Relaxed;
            let what = arg.to_string();
            if ASKING.swap(true, Relaxed) && what == "now" {
                return;
            }
            std::thread::spawn(move || {
                let now = ableton::transport(&what);
                ASKING.store(false, Relaxed);
                on_main(move || match now {
                    Some(v) => emit("liveNow", &v),
                    None => emit("live", &ableton::state()),
                });
            });
        }
        "heldShow" => {
            let _ = std::fs::create_dir_all(held_dir());
            sys::run(Command::new("/usr/bin/open").arg(held_dir()));
        }
        "login" => {
            let s = unsafe { SMAppService::mainAppService() };
            let r = unsafe { if on { s.registerAndReturnError() } else { s.unregisterAndReturnError() } };
            if let Err(e) = r {
                emit_here("toast", &json!(format!("Login item: {}", e.localizedDescription())));
            }
            emit("login", &json!(login_enabled()));
        }
        #[cfg(debug_assertions)]
        "testRipple" => {
            ui(|u| u.layers.swell(NSPoint::new(m["x"].as_f64().unwrap_or(500.0), m["y"].as_f64().unwrap_or(500.0)), 6.0));
        }
        #[cfg(debug_assertions)]
        "testMouse" => {
            let at = NSPoint::new(m["x"].as_f64().unwrap_or(0.0), m["y"].as_f64().unwrap_or(0.0));
            FAKE_MOUSE.set(m["x"].is_number().then_some((at, m["down"] == true)));
            track();
        }
        #[cfg(debug_assertions)]
        "testClip" => {
            let body = match m["file"].as_str() {
                Some(f) if m["raw"] == true => clip::Body::Image(std::fs::read(f).unwrap_or_default(), true),
                Some(f) => clip::Body::Files(vec![f.into()]),
                None => clip::Body::Text(arg.into()),
            };
            let v = st(|s| {
                s.clips.add(body, "Test".into(), false);
                s.clips.json()
            });
            emit("clips", &v);
        }
        #[cfg(debug_assertions)]
        "testFire" => {
            st(|s| s.saved.timers.iter_mut().for_each(|t| t.fire_at = timers::now()));
            timers_changed();
        }
        #[cfg(debug_assertions)]
        "log" => eprintln!("{arg}"),
        "plugShow" => plugins::show(&m),
        "plugHide" => plugins::hide(),
        "plugList" => plugins::browse(),
        "plugGet" => plugins::get(arg),
        "plugDel" => plugins::remove(arg),
        "homeSet" => plugins::home_connect(m["url"].as_str().unwrap_or("").into(), m["token"].as_str().unwrap_or("").into()),
        "homeForget" => plugins::home_forget(),
        "plugNet" => plugins::set_net(m["key"].as_str().unwrap_or(""), on),
        "reposAllow" => plugins::allow_others(on),
        "repoAdd" => plugins::add_repo(arg),
        "repoDel" => plugins::remove_repo(arg),
        "updateLook" => drop(std::thread::spawn(|| update::look(true))),
        "updateInstall" => drop(std::thread::spawn(update::install)),
        "quit" => quit(),
        other => eprintln!("ledge: unknown message {other}"),
    }
}

// ---------- Objective-C classes ----------

/// What a key with Command does to text.
fn edit_key(e: &NSEvent) -> Option<objc2::runtime::Sel> {
    let held = e.modifierFlags() & (NSEventModifierFlags::Command | NSEventModifierFlags::Shift | NSEventModifierFlags::Option | NSEventModifierFlags::Control);
    let shift = held == NSEventModifierFlags::Command | NSEventModifierFlags::Shift;
    if held != NSEventModifierFlags::Command && !shift {
        return None;
    }
    match (e.charactersIgnoringModifiers()?.to_string().to_lowercase().as_str(), shift) {
        ("v", false) => Some(sel!(paste:)),
        ("c", false) => Some(sel!(copy:)),
        ("x", false) => Some(sel!(cut:)),
        ("a", false) => Some(sel!(selectAll:)),
        ("z", false) => Some(sel!(undo:)),
        ("z", true) => Some(sel!(redo:)),
        _ => None,
    }
}

define_class!(
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "LedgePanel"]
    struct Panel;

    impl Panel {
        // Only take the keyboard when a text field or the hotkey asks for it.
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            ALLOW_KEY.get()
        }

        // Ledge has no menus, and these keys normally come from the Edit menu.
        #[unsafe(method(performKeyEquivalent:))]
        fn key_equivalent(&self, e: &NSEvent) -> bool {
            let done: bool = unsafe { msg_send![super(self), performKeyEquivalent: e] };
            let what = if done { None } else { edit_key(e) };
            // Some pages' Copy buttons leave nothing behind. Say so, or pasting just looks broken.
            if what == Some(sel!(paste:)) && NSPasteboard::generalPasteboard().stringForType(unsafe { NSPasteboardTypeString }).is_none_or(|s| s.length() == 0) {
                let id = UI.with_borrow(|u| u.iter().find(|u| std::ptr::eq::<NSPanel>(&**u.panel, &**self)).map_or(0, |u| u.id));
                at_dock(id, || emit_here("toast", &json!("There is no text to paste. Copy it again")));
            }
            done || what.is_some_and(|what| self.firstResponder().is_some_and(|r| unsafe { r.tryToPerform_with(what, None) }))
        }

        // Allow sitting over the menu bar.
        #[unsafe(method(constrainFrameRect:toScreen:))]
        fn constrain(&self, r: NSRect, _s: Option<&NSScreen>) -> NSRect {
            r
        }
    }
);

define_class!(
    #[unsafe(super(WKWebView))]
    #[thread_kind = MainThreadOnly]
    #[name = "LedgeWeb"]
    struct Web;

    impl Web {
        #[unsafe(method(acceptsFirstMouse:))]
        fn first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(draggingEntered:))]
        fn drag_entered(&self, i: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            let op = drop_op(i);
            if op != NSDragOperation::None || FROM_LIVE.get().is_some() {
                at_web(self, || {
                    open(Some("shelf"));
                    emit_here("dropping", &json!(true));
                });
            }
            op
        }

        #[unsafe(method(draggingUpdated:))]
        fn drag_updated(&self, i: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            drop_op(i)
        }

        // Live may not let its own things go to other apps. The drag then ends here without a drop.
        #[unsafe(method(draggingEnded:))]
        fn drag_ended(&self, _i: &ProtocolObject<dyn NSDraggingInfo>) {
            if let Some(what) = FROM_LIVE.take() {
                at_web(self, || {
                    if pointer_inside() {
                        hold_from_live(what);
                    }
                });
            }
        }

        #[unsafe(method(draggingExited:))]
        fn drag_exited(&self, _i: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            at_web(self, || emit_here("dropping", &json!(false)));
        }

        #[unsafe(method(prepareForDragOperation:))]
        fn drag_prepare(&self, _i: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            true
        }

        #[unsafe(method(performDragOperation:))]
        fn drag_perform(&self, i: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            at_web(self, || emit_here("dropping", &json!(false)));
            if let Some(what) = FROM_LIVE.take() {
                at_web(self, || hold_from_live(what));
                return true.into();
            }
            let paths = clip::file_paths(&i.draggingPasteboard());
            let ok = !paths.is_empty();
            shelve(paths);
            ok
        }

        #[unsafe(method(concludeDragOperation:))]
        fn drag_conclude(&self, _i: Option<&ProtocolObject<dyn NSDraggingInfo>>) {}
    }
);

/// Runs `f` for the dock this web view belongs to.
fn at_web<R>(web: &WKWebView, f: impl FnOnce() -> R) -> R {
    let id = UI.with_borrow(|u| u.iter().find(|u| std::ptr::eq::<WKWebView>(&**u.web, web)).map_or(0, |u| u.id));
    at_dock(id, f)
}

fn drop_op(i: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
    // The shelf only remembers where a file is, so it never moves the original.
    let mask = i.draggingSourceOperationMask();
    let ours = i.draggingSource().is_some();
    let pb = i.draggingPasteboard();
    let files = !clip::file_paths(&pb).is_empty();
    FROM_LIVE.set(if ours || files { None } else { ableton::held(&pb) });
    if ours || !(files || FROM_LIVE.get().is_some()) {
        return NSDragOperation::None;
    }
    // Live takes back what it hears was linked or moved, so a copy comes first there.
    let first = if files { NSDragOperation::Link } else { NSDragOperation::Copy };
    [first, NSDragOperation::Copy, NSDragOperation::Generic]
        .into_iter()
        .find(|o| mask.contains(*o))
        .unwrap_or(NSDragOperation::None)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "LedgeDragSource"]
    struct DragSource;

    unsafe impl NSObjectProtocol for DragSource {}

    unsafe impl NSDraggingSource for DragSource {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn mask(&self, _s: &NSDraggingSession, _c: NSDraggingContext) -> NSDragOperation {
            // Same rules as dragging from Finder.
            NSDragOperation::Copy | NSDragOperation::Move | NSDragOperation::Link | NSDragOperation::Generic
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn ended(&self, _s: &NSDraggingSession, _p: NSPoint, op: NSDragOperation) {
            let paths = DRAGGING.take();
            if op != NSDragOperation::None {
                unshelve(|p| paths.contains(p));
            }
        }
    }
);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "LedgeBridge"]
    struct Bridge;

    unsafe impl NSObjectProtocol for Bridge {}

    unsafe impl WKScriptMessageHandler for Bridge {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn receive(&self, _c: &WKUserContentController, m: &WKScriptMessage) {
            if let Some(v) = unsafe { m.body() }.downcast_ref::<NSString>().and_then(|s| serde_json::from_str(&s.to_string()).ok()) {
                let web = unsafe { m.webView() };
                if let Some(web) = web {
                    at_web(&web, || on_message(v));
                }
            }
        }
    }
);

/// WebKit holds pages near 60 fps unless this private switch is off. Skipped if it ever goes away.
fn full_rate(p: &WKPreferences) {
    let cls = objc2::class!(WKPreferences);
    if !p.respondsToSelector(objc2::sel!(_setEnabled:forFeature:)) {
        return;
    }
    unsafe {
        let has: bool = msg_send![cls, respondsToSelector: objc2::sel!(_features)];
        if !has {
            return;
        }
        let all: Retained<NSArray<AnyObject>> = msg_send![cls, _features];
        for f in all.iter() {
            let key: Retained<NSString> = msg_send![&*f, key];
            if key.to_string() == "PreferPageRenderingUpdatesNear60FPSEnabled" {
                let _: () = msg_send![p, _setEnabled: false, forFeature: &*f];
            }
        }
    }
}

fn build(mtm: MainThreadMarker, scale: f64) {
    let full = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(shape::WIN_W, shape::WIN_H));

    let panel: Retained<Panel> = unsafe {
        msg_send![Panel::alloc(mtm), initWithContentRect: full,
            styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            backing: NSBackingStoreType::Buffered, defer: false]
    };
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setLevel(NSStatusWindowLevel + 1);
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    // The system shadow also draws a light one-pixel rim; the shape has its own shadow.
    panel.setHasShadow(false);
    panel.setIgnoresMouseEvents(true);
    panel.setAcceptsMouseMovedEvents(true);
    panel.setHidesOnDeactivate(false);
    // Tests can run without showing anything.
    #[cfg(debug_assertions)]
    if std::env::var_os("LEDGE_GHOST").is_some() {
        panel.setAlphaValue(0.0);
    }
    panel.setMovable(false);
    panel.setAppearance(NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref());

    let host = NSView::initWithFrame(NSView::alloc(mtm), full);
    let clip = NSView::initWithFrame(NSView::alloc(mtm), full);
    host.addSubview(&clip);

    let bridge: Retained<Bridge> = unsafe { msg_send![Bridge::alloc(mtm), init] };
    let web: Retained<Web> = unsafe {
        let cfg = WKWebViewConfiguration::new(mtm);
        cfg.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
        cfg.userContentController().addScriptMessageHandler_name(ProtocolObject::from_ref(&*bridge), ns_string!("ledge"));
        full_rate(&cfg.preferences());
        msg_send![Web::alloc(mtm), initWithFrame: full, configuration: &*cfg]
    };
    unsafe {
        let _: () = msg_send![&*web, setValue: &*NSNumber::new_bool(false), forKey: ns_string!("drawsBackground")];
    }
    web.registerForDraggedTypes(&NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }, &NSString::from_str(ableton::MARKER)]));
    clip.addSubview(&web);
    panel.setContentView(Some(&host));
    let layers = shape::Layers::new(&host, &clip, scale);

    let drag: Retained<DragSource> = unsafe { msg_send![DragSource::alloc(mtm), init] };
    UI.with_borrow_mut(|u| u.push(Rc::new(Ui { id: HERE.get(), panel: panel.clone(), web: web.clone(), clip, page: RefCell::new(None), layers, drag })));
    dress(&st(|s| s.saved.prefs.clone()));

    unsafe { web.loadHTMLString_baseURL(&NSString::from_str(include_str!("../ui/index.html")), None) };
    layout(false);
    panel.orderFrontRegardless();
}

fn main() {
    let mtm = mtm();
    let app = NSApplication::sharedApplication(mtm);

    // A second copy would double-record the clipboard and ring twice.
    if let Some(id) = NSBundle::mainBundle().bundleIdentifier() {
        if NSRunningApplication::runningApplicationsWithBundleIdentifier(&id).len() > 1 {
            eprintln!("ledge: already running");
            return;
        }
    }
    // A test can ask for an ordinary app, which screen tools can see.
    let plain = cfg!(debug_assertions) && std::env::var_os("LEDGE_PLAIN").is_some();
    app.setActivationPolicy(if plain { NSApplicationActivationPolicy::Regular } else { NSApplicationActivationPolicy::Accessory });

    let saved: Saved = std::fs::read(state_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut clips = clip::Clips::new();
    for p in saved.pins.iter().rev() {
        clips.add(clip::Body::Text(p.clone()), String::new(), true);
    }
    let mut saved = saved;
    // Something left ringing at quit should ring again.
    saved.timers.iter_mut().for_each(|t| t.ringing = false);
    let next_id = saved.timers.iter().map(|t| t.id).max().unwrap_or(0);
    ST.set(Some(State { saved, clips, next_id, ring_ticks: 0 }));

    plugins::start();
    if plugins::has_lights() {
        lights::resume();
    }
    match_screens();
    apply_prefs();
    update::start();
    watch_pointer();
    media::start();
    sys::start();

    // Control-Option-D
    let keys = global_hotkey::GlobalHotKeyManager::new();
    if let Ok(k) = &keys {
        use global_hotkey::{hotkey::*, GlobalHotKeyEvent, HotKeyState};
        if let Err(e) = k.register(HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyD)) {
            eprintln!("ledge: hotkey unavailable: {e}");
        }
        GlobalHotKeyEvent::set_event_handler(Some(|e: GlobalHotKeyEvent| {
            if e.state == HotKeyState::Pressed {
                on_main(hotkey);
            }
        }));
    }

    // Debug builds run each stdin line as JavaScript in the UI, for testing.
    #[cfg(debug_assertions)]
    std::thread::spawn(|| {
        for l in std::io::stdin().lines().map_while(Result::ok) {
            // "2: code" goes to the second dock.
            let (n, code) = l.split_once(": ").and_then(|(n, c)| Some((n.parse::<usize>().ok()?, c.to_string()))).unwrap_or((1, l.clone()));
            on_main(move || {
                if let Some(d) = docks().get(n - 1) {
                    at_dock(*d, || eval(&code));
                }
            });
        }
    });

    let block = RcBlock::new(|_t: std::ptr::NonNull<NSTimer>| tick());
    let t = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.4, true, &block) };
    t.setTolerance(0.1);
    app.run();
}
