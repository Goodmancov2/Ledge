use crate::{emit, on_main};
use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_event_kit::{EKAuthorizationStatus, EKEntityType, EKEventStore};
use objc2_foundation::{NSDate, NSError};
use serde_json::{json, Value};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// Whether the dock is open; the stats thread idles while it is closed.
pub static OPEN: AtomicBool = AtomicBool::new(false);
static AWAKE: Mutex<Option<Child>> = Mutex::new(None);

/// Fire and forget, reaping the child on a background thread.
pub fn run(cmd: &mut Command) {
    if let Ok(mut c) = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        std::thread::spawn(move || c.wait());
    }
}

fn output(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn battery() -> Value {
    let s = output("/usr/bin/pmset", &["-g", "batt"]);
    let pct = s.split('%').next().and_then(|p| p.rsplit(|c: char| !c.is_ascii_digit()).next()).and_then(|p| p.parse::<u8>().ok());
    match pct.filter(|_| s.contains("InternalBattery")) {
        Some(p) => json!({"pct": p, "ac": s.contains("AC Power")}),
        None => Value::Null,
    }
}

pub fn start() {
    std::thread::spawn(|| {
        let mut s = sysinfo::System::new();
        let mut n = 0u32;
        let mut batt = Value::Null;
        loop {
            if OPEN.load(Ordering::Relaxed) {
                s.refresh_cpu_usage();
                s.refresh_memory();
                if n % 15 == 0 {
                    batt = battery();
                }
                n += 1;
                let v = json!({
                    "cpu": s.global_cpu_usage(),
                    "mem": s.used_memory() as f64 / s.total_memory().max(1) as f64 * 100.0,
                    "battery": batt,
                    "awake": awake(),
                });
                on_main(move || emit("stats", &v));
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

pub fn awake() -> bool {
    AWAKE.lock().unwrap().is_some()
}

pub fn set_awake(on: bool) {
    let mut a = AWAKE.lock().unwrap();
    if let Some(mut c) = a.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    if on {
        // -w ties it to us, so it can't outlive the app even after a crash.
        *a = Command::new("/usr/bin/caffeinate").args(["-di", "-w", &std::process::id().to_string()]).spawn().ok();
    }
}

pub fn send_volume() {
    std::thread::spawn(|| {
        let s = output("/usr/bin/osascript", &["-e", "set v to get volume settings", "-e", "(output volume of v as text) & \",\" & (output muted of v as text)"]);
        let (v, m) = s.split_once(',').unwrap_or(("", ""));
        // HDMI/DisplayPort outputs report "missing value".
        let v = json!({"level": v.parse::<i64>().ok(), "muted": m == "true"});
        on_main(move || emit("volume", &v));
    });
}

pub fn set_volume(n: i64) {
    run(Command::new("/usr/bin/osascript").args(["-e", &format!("set volume output volume {}", n.clamp(0, 100))]));
}

pub fn set_muted(m: bool) {
    run(Command::new("/usr/bin/osascript").args(["-e", &format!("set volume output muted {m}")]));
}

pub fn toggle_dark() {
    run(Command::new("/usr/bin/osascript").args(["-e", "tell application \"System Events\" to tell appearance preferences to set dark mode to not dark mode"]));
}

pub fn send_events() {
    let status = unsafe { EKEventStore::authorizationStatusForEntityType(EKEntityType::Event) };
    if status == EKAuthorizationStatus::NotDetermined {
        return emit("events", &json!({"access": "ask"}));
    }
    if status != EKAuthorizationStatus::FullAccess {
        return emit("events", &json!({"access": "denied"}));
    }
    let hidden = crate::hidden_events();
    std::thread::spawn(move || {
        let mut skipped = 0;
        let list: Vec<Value> = unsafe {
            let store = EKEventStore::new();
            let start = NSDate::now();
            let end = NSDate::dateWithTimeIntervalSinceNow(24.0 * 3600.0);
            let p = store.predicateForEventsWithStartDate_endDate_calendars(&start, &end, None);
            let mut v: Vec<(f64, Value)> = store
                .eventsMatchingPredicate(&p)
                .iter()
                .filter(|e| !e.isAllDay())
                .filter_map(|e| {
                    let s = e.startDate().timeIntervalSince1970();
                    // A repeating event shares one identifier, so the start time tells them apart.
                    let key = format!("{}@{s}", e.eventIdentifier().map(|i| i.to_string()).unwrap_or_default());
                    if hidden.contains(&key) {
                        skipped += 1;
                        return None;
                    }
                    Some((s, json!({"key": key, "title": e.title().to_string(), "start": s * 1000.0, "end": e.endDate().timeIntervalSince1970() * 1000.0})))
                })
                .collect();
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
            v.into_iter().take(4).map(|e| e.1).collect()
        };
        on_main(move || emit("events", &json!({"access": "ok", "list": list, "hidden": skipped})));
    });
}

pub fn ask_events() {
    let done = RcBlock::new(|_ok: Bool, _e: *mut NSError| on_main(send_events));
    unsafe {
        let store = EKEventStore::new();
        store.requestFullAccessToEventsWithCompletion(RcBlock::as_ptr(&done));
        // The store must outlive the permission prompt.
        std::mem::forget(store);
    }
}
