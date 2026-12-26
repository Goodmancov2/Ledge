mod clip;
mod img;
mod media;
mod shape;
mod sys;
mod timers;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use objc2_web_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::SystemTime;
use timers::Timer;

/// Width of the drawn notch on displays that have none.
const FAKE_NOTCH: f64 = 190.0;

struct Ui {
    panel: Retained<Panel>,
    web: Retained<Web>,
    layers: shape::Layers,
    sound: RefCell<Option<Retained<NSSound>>>,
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
    /// Ripple the edge when the pointer enters.
    ripple: bool,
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
        }
    }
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
    prefs: Prefs,
}

struct State {
    saved: Saved,
    clips: clip::Clips,
    next_id: u64,
    ring_ticks: u32,
}

thread_local! {
    static UI: OnceCell<Ui> = const { OnceCell::new() };
    static ST: RefCell<Option<State>> = const { RefCell::new(None) };
    static OPEN: Cell<bool> = const { Cell::new(false) };
    /// Keep open although the pointer is elsewhere (hotkey, ringing).
    static STICKY: Cell<bool> = const { Cell::new(false) };
    static PINNED: Cell<bool> = const { Cell::new(false) };
    static ALLOW_KEY: Cell<bool> = const { Cell::new(false) };
    static AWAY: Cell<u32> = const { Cell::new(0) };
    static CLOSED_W: Cell<f64> = const { Cell::new(FAKE_NOTCH) };
    static OPEN_SIZE: Cell<(f64, f64)> = const { Cell::new((620.0, 200.0)) };
    /// Where the shape is (or is heading), in screen coordinates.
    static AREA: Cell<NSRect> = const { Cell::new(NSRect::ZERO) };
    static INSIDE: Cell<bool> = const { Cell::new(false) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
    static ICONS: RefCell<HashMap<String, (Option<SystemTime>, Option<String>)>> = RefCell::new(HashMap::new());
    static SCREEN: Cell<(NSRect, f64)> = const { Cell::new((NSRect::ZERO, 0.0)) };
    static DRAGGING: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

// ---------- plumbing ----------

pub fn on_main(f: impl FnOnce() + Send + 'static) {
    dispatch2::DispatchQueue::main().exec_async(f);
}

fn later(ms: u64, f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(ms));
        on_main(f);
    });
}

/// Sends an event to the web UI.
pub fn emit(kind: &str, v: &Value) {
    eval(&format!("ledge.on({},{})", json!(kind), v));
}

fn eval(js: &str) {
    ui(|u| unsafe { u.web.evaluateJavaScript_completionHandler(&NSString::from_str(js), None) });
}

fn ui<R>(f: impl FnOnce(&Ui) -> R) -> Option<R> {
    UI.with(|u| u.get().map(f))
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

/// The screen with the menu bar: (frame, menu bar height, notch width, notch height).
fn screen() -> (NSRect, f64, f64, f64) {
    let Some(s) = NSScreen::screens(mtm()).firstObject() else { return (NSRect::ZERO, 24.0, 0.0, 0.0) };
    let f = s.frame();
    let v = s.visibleFrame();
    let bar = f.origin.y + f.size.height - v.origin.y - v.size.height;
    let bar = if bar < 20.0 { NSStatusBar::systemStatusBar().thickness() } else { bar };
    let inset = s.safeAreaInsets().top;
    let notch = if inset > 0.0 {
        f.size.width - s.auxiliaryTopLeftArea().size.width - s.auxiliaryTopRightArea().size.width
    } else {
        0.0
    };
    (f, bar, notch, inset)
}

fn layout(animate: bool) {
    let (f, bar, real_notch, _) = screen();
    let prefs = st(|s| s.saved.prefs.clone());
    let (open, notch) = (OPEN.get(), prefs.shape != "pill");
    let closed_h = if notch { bar } else { 30.0 };
    let (w, h) = if open { OPEN_SIZE.get() } else { (CLOSED_W.get(), closed_h) };
    let s = shape::Shape {
        notch,
        w,
        h,
        gap: if notch { 0.0 } else { prefs.pill_gap },
        radius: if open { 28.0 } else if notch { 10.0 } else { 15.0 },
    };
    let win = NSRect::new(
        NSPoint::new((f.origin.x + (f.size.width - shape::WIN_W) / 2.0).round(), f.origin.y + f.size.height - shape::WIN_H + shape::OVER),
        NSSize::new(shape::WIN_W, shape::WIN_H),
    );
    let (at, size) = shape::rect(s);
    AREA.set(NSRect::new(NSPoint::new(win.origin.x + at.x, win.origin.y + at.y), size));
    ui(|u| {
        if u.panel.frame() != win {
            u.panel.setFrame_display(win, true);
        }
        u.layers.morph(s, open, animate, calm());
    });
    emit("geom", &json!({
        "open": open, "shape": prefs.shape, "bar": closed_h, "top": shape::OVER + s.gap, "closedW": CLOSED_W.get(),
        "hole": if notch { real_notch } else { 0.0 },
        "base": if !notch { 0.0 } else if real_notch > 0.0 { real_notch } else { FAKE_NOTCH },
    }));
    track();
}

/// Applies settings that live outside the web UI.
fn apply_prefs() {
    let p = st(|s| {
        s.clips.record = s.saved.prefs.record_clips;
        s.clips.max = s.saved.prefs.max_clips;
        s.saved.prefs.clone()
    });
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
        if let Some(s) = NSSound::soundNamed(&NSString::from_str(&p.sound)) {
            s.setLoops(true);
            if let Some(old) = u.sound.replace(Some(s)) {
                old.stop();
            }
        }
    });
}

fn set_prefs(v: Value) {
    let Ok(mut p) = serde_json::from_value::<Prefs>(v) else { return };
    p.pill_gap = p.pill_gap.clamp(0.0, 80.0);
    p.max_clips = p.max_clips.clamp(10, 500);
    for m in [&mut p.focus, &mut p.rest, &mut p.long_rest] {
        *m = (*m).clamp(1, 180);
    }
    let old = st(|s| std::mem::replace(&mut s.saved.prefs, p.clone()));
    apply_prefs();
    if old.sound != p.sound {
        // Play the new sound once as a preview.
        ui(|u| u.sound.borrow().as_ref().map(|s| s.play()));
        later(900, || {
            if !st(|s| s.saved.timers.iter().any(|t| t.ringing)) {
                ui(|u| u.sound.borrow().as_ref().map(|s| s.stop()));
            }
        });
    }
    save();
    emit("prefs", &json!(p));
    if old.shape != p.shape || old.pill_gap != p.pill_gap {
        STICKY.set(true); // the dock may move out from under the pointer
        later(2500, || STICKY.set(st(|s| s.saved.timers.iter().any(|t| t.ringing))));
        layout(true);
    }
}

fn calm() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

fn pointer_inside() -> bool {
    let (p, f) = (NSEvent::mouseLocation(), AREA.get());
    // Open-ended above, so the very top row of pixels counts.
    p.x >= f.origin.x - 4.0 && p.x <= f.origin.x + f.size.width + 4.0 && p.y >= f.origin.y - 4.0
}

/// The window is much larger than the shape, so it only accepts the mouse while the
/// pointer is over the shape. Everywhere else, clicks go to the app below.
fn track() {
    let inside = pointer_inside();
    if INSIDE.replace(inside) == inside {
        return;
    }
    let ripple = inside && !calm() && st(|s| s.saved.prefs.ripple);
    ui(|u| {
        u.panel.setIgnoresMouseEvents(!inside);
        if ripple {
            let (p, o) = (NSEvent::mouseLocation(), u.panel.frame().origin);
            u.layers.ripple(NSPoint::new(p.x - o.x, p.y - o.y), if OPEN.get() { 3.5 } else { 2.5 });
        }
    });
    if inside && !OPEN.get() && st(|s| s.saved.prefs.open_on != "click") && NSEvent::pressedMouseButtons() == 0 {
        // A short dwell, so passing over the menu bar doesn't open it.
        later(140, || {
            if pointer_inside() {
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
        track();
        if NSEvent::pressedMouseButtons() == 0 {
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
        track();
        if e.r#type() == NSEventType::LeftMouseDown {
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

fn open(tab: Option<&str>) {
    AWAY.set(0);
    if let Some(t) = tab {
        emit("tab", &json!(t));
    }
    if OPEN.replace(true) {
        return;
    }
    sys::OPEN.store(true, Ordering::Relaxed);
    layout(true);
    // Keep the main thread free until the shape has settled.
    later(350, || {
        emit_shelf(); // files may have moved since last time
        sys::send_volume();
        sys::send_events();
    });
}

fn close() {
    STICKY.set(false);
    release_key();
    if OPEN.replace(false) {
        sys::OPEN.store(false, Ordering::Relaxed);
        layout(true);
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

fn urls(paths: &[String]) -> Vec<Retained<NSURL>> {
    paths.iter().filter(|p| std::path::Path::new(p).exists()).map(|p| NSURL::fileURLWithPath(&NSString::from_str(p))).collect()
}

fn drag_out(paths: Vec<String>) {
    let urls = urls(&paths);
    if urls.is_empty() {
        return;
    }
    DRAGGING.set(paths.clone());
    ui(|u| {
        let at = u.panel.mouseLocationOutsideOfEventStream();
        let Some(ev) = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            NSEventType::LeftMouseDragged, at, NSEventModifierFlags::empty(), NSProcessInfo::processInfo().systemUptime(),
            u.panel.windowNumber(), None, 0, 1, 1.0,
        ) else { return };
        let p = u.web.convertPoint_fromView(at, None);
        let items: Vec<_> = urls
            .iter()
            .enumerate()
            .map(|(i, url)| {
                let it = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), ProtocolObject::from_ref(&**url));
                let icon = NSWorkspace::sharedWorkspace().iconForFile(&url.path().unwrap_or_default());
                let o = i.min(6) as f64 * 5.0;
                unsafe { it.setDraggingFrame_contents(NSRect::new(NSPoint::new(p.x - 24.0 + o, p.y - 24.0 + o), NSSize::new(48.0, 48.0)), Some(&icon)) };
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
        STICKY.set(false);
        ui(|u| u.sound.borrow().as_ref().map(|s| s.stop()));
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
    let (fired, ringing) = st(|s| {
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
        open(Some("time"));
        ui(|u| u.sound.borrow().as_ref().map(|s| s.play()));
        STICKY.set(true);
        if !still {
            later(3000, || {
                if !st(|s| s.saved.timers.iter().any(|t| t.ringing)) {
                    STICKY.set(false);
                    ui(|u| u.sound.borrow().as_ref().map(|s| s.stop()));
                }
            });
        }
    }
    // Stop the noise after a minute; the dock stays open.
    if ringing && st(|s| s.ring_ticks) == 150 {
        ui(|u| u.sound.borrow().as_ref().map(|s| s.stop()));
    }

    track();
    let (f, bar, ..) = screen();
    if SCREEN.replace((f, bar)) != (f, bar) {
        layout(false);
    }

    if OPEN.get() {
        let keyed = ui(|u| u.panel.isKeyWindow()).unwrap_or(false);
        if pointer_inside() || STICKY.get() || PINNED.get() || keyed {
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

fn hotkey() {
    if OPEN.get() {
        PINNED.set(false);
        emit("pin", &json!(false));
        close();
    } else {
        open(None);
        take_key(); // being key keeps it open until focus moves elsewhere
    }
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
            emit("symbols", &img::symbols());
            emit("prefs", &st(|s| json!(s.saved.prefs)));
            layout(false);
            emit_shelf();
            emit_timers();
            emit("clips", &st(|s| s.clips.json()));
            emit("login", &json!(login_enabled()));
        }
        "closedWidth" => {
            let w = m["v"].as_f64().unwrap_or(FAKE_NOTCH).clamp(60.0, 460.0).round();
            if CLOSED_W.replace(w) != w && !OPEN.get() {
                layout(true);
            }
        }
        "openSize" => {
            let n = |k: &str, d: f64, hi: f64| m[k].as_f64().unwrap_or(d).clamp(120.0, hi).round();
            let v = (n("w", 620.0, 900.0), n("h", 200.0, 640.0));
            if OPEN_SIZE.replace(v) != v && OPEN.get() {
                layout(true);
            }
        }
        "prefs" => set_prefs(m["v"].clone()),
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
        "shelfDel" => unshelve(|p| p == arg),
        "shelfClear" => unshelve(|_| true),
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
        "login" => {
            let s = unsafe { SMAppService::mainAppService() };
            let r = unsafe { if on { s.registerAndReturnError() } else { s.unregisterAndReturnError() } };
            if let Err(e) = r {
                emit("toast", &json!(format!("Login item: {}", e.localizedDescription())));
            }
            emit("login", &json!(login_enabled()));
        }
        #[cfg(debug_assertions)]
        "testRipple" => {
            ui(|u| u.layers.ripple(NSPoint::new(m["x"].as_f64().unwrap_or(500.0), m["y"].as_f64().unwrap_or(500.0)), 3.5));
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
        "quit" => {
            sys::set_awake(false);
            NSApplication::sharedApplication(mtm()).terminate(None);
        }
        other => eprintln!("ledge: unknown message {other}"),
    }
}

// ---------- Objective-C classes ----------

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
            if op != NSDragOperation::None {
                open(Some("shelf"));
                emit("dropping", &json!(true));
            }
            op
        }

        #[unsafe(method(draggingUpdated:))]
        fn drag_updated(&self, i: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            drop_op(i)
        }

        #[unsafe(method(draggingExited:))]
        fn drag_exited(&self, _i: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            emit("dropping", &json!(false));
        }

        #[unsafe(method(prepareForDragOperation:))]
        fn drag_prepare(&self, _i: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            true
        }

        #[unsafe(method(performDragOperation:))]
        fn drag_perform(&self, i: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            emit("dropping", &json!(false));
            let paths = clip::file_paths(&i.draggingPasteboard());
            let ok = !paths.is_empty();
            shelve(paths);
            ok
        }

        #[unsafe(method(concludeDragOperation:))]
        fn drag_conclude(&self, _i: Option<&ProtocolObject<dyn NSDraggingInfo>>) {}
    }
);

fn drop_op(i: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
    // The shelf only remembers where a file is, so it never moves the original.
    let mask = i.draggingSourceOperationMask();
    let ours = i.draggingSource().is_some();
    if ours || clip::file_paths(&i.draggingPasteboard()).is_empty() {
        return NSDragOperation::None;
    }
    [NSDragOperation::Link, NSDragOperation::Copy, NSDragOperation::Generic]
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
                on_message(v);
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

fn build(mtm: MainThreadMarker) {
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
    web.registerForDraggedTypes(&NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]));
    clip.addSubview(&web);
    panel.setContentView(Some(&host));
    let layers = shape::Layers::new(&host, &clip, NSScreen::screens(mtm).firstObject().map_or(2.0, |s| s.backingScaleFactor()));

    let drag: Retained<DragSource> = unsafe { msg_send![DragSource::alloc(mtm), init] };
    let _ = UI.with(|u| u.set(Ui { panel: panel.clone(), web: web.clone(), layers, sound: RefCell::new(None), drag }));
    apply_prefs();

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
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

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

    build(mtm);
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
            on_main(move || eval(&l));
        }
    });

    let block = RcBlock::new(|_t: std::ptr::NonNull<NSTimer>| tick());
    let t = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.4, true, &block) };
    t.setTolerance(0.1);
    app.run();
}
