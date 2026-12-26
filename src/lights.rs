//! The lights on the back of a Philips Evnia 32M2N8900. They are a standard HID LampArray, so the
//! only things Ledge ever sends are colours, and who is in charge of them: the Mac or the monitor.

use objc2::rc::{autoreleasepool, Retained};
use objc2_foundation::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

type Rgb = [u8; 3];
type Done = Box<dyn FnOnce(bool) + Send>;

pub enum Want {
    /// One to five colours, spread from left to right, the seconds it takes to get there, and how they move.
    Show(Vec<Rgb>, f32, Option<Motion>),
    /// Hands the lights back to the mode picked in the monitor's own menu.
    Monitor,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
enum Way {
    /// The colours glide sideways.
    Drift,
    /// A band of light crosses from left to right.
    Wave,
    /// All lamps grow dim and bright together.
    Breathe,
    /// Every lamp wavers by itself, like a fire.
    Flicker,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Motion {
    way: Way,
    /// From 0 to 100. 50 is the normal speed, and the ends are four times slower and faster.
    speed: u8,
}

impl Motion {
    fn from(m: &Value) -> Option<Motion> {
        Some(Motion { way: serde_json::from_value(m["way"].clone()).ok()?, speed: m["speed"].as_u64().unwrap_or(50).min(100) as u8 })
    }

    fn rate(&self) -> f32 {
        let r = 4f32.powf((self.speed as f32 - 50.0) / 50.0);
        // Never close to the three flashes a second that can be harmful.
        if self.way == Way::Flicker { r.min(2.0) } else { r }
    }

    /// The lamps after `t` seconds at normal speed. The plugin's page and the Evnia Lights app draw the same.
    fn lamps(&self, c: &[Rgb], at: &[f32], t: f32) -> Vec<Rgb> {
        let still = spread(c, at);
        let scale = |c: Rgb, k: f32| c.map(|x| (x as f32 * k).round() as u8);
        match self.way {
            Way::Drift => {
                let round = around(c);
                at.iter().map(|x| { let p = (x * 0.5 - t / 16.0).rem_euclid(1.0) * round.len() as f32; let i = p as usize % round.len(); mix(round[i], round[(i + 1) % round.len()], p.fract()) }).collect()
            }
            Way::Wave => {
                let head = (t / 5.0).fract() * 1.8 - 0.4;
                still.into_iter().zip(at).map(|(c, x)| scale(c, 0.2 + 0.8 * (-((x - head) / 0.2).powi(2)).exp())).collect()
            }
            Way::Breathe => {
                let k = 0.6 + 0.4 * (t / 6.0 * std::f32::consts::TAU).cos();
                still.into_iter().map(|c| scale(c, k)).collect()
            }
            Way::Flicker => {
                let noise = |i: usize, n: i64| { let s = ((i as f32) * 12.9898 + (n.rem_euclid(4096)) as f32 * 78.233).sin() * 437.585; s - s.floor() };
                let (n, f) = (t * 1.5, (t * 1.5).fract());
                let f = f * f * (3.0 - 2.0 * f);
                still.into_iter().enumerate().map(|(i, c)| { let (a, b) = (noise(i, n as i64), noise(i, n as i64 + 1)); scale(c, 0.45 + 0.55 * (a + (b - a) * f)) }).collect()
            }
        }
    }
}

/// Colours that come back to where they began. One colour gets its neighbours, and white gets shade.
fn around(c: &[Rgb]) -> Vec<Rgb> {
    let [one] = c else { return if c.len() == 2 { c.to_vec() } else { c.iter().chain(c[1..c.len() - 1].iter().rev()).copied().collect() } };
    let [r, g, b] = *one;
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    if (max - min) as u32 * 5 < max as u32 {
        return vec![*one, one.map(|x| (x as f32 * 0.35).round() as u8)];
    }
    // A step towards the next and the last of the three lights in the lamp.
    vec![*one, mix(*one, [g, b, r], 0.35), *one, mix(*one, [b, r, g], 0.35)]
}

/// Movement that goes on when the plugin isn't on show.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Moving {
    /// With the brightness in them.
    colours: Vec<Rgb>,
    motion: Motion,
}

/// Lights that take their colours from the song's artwork.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Follow {
    level: u8,
    /// Seconds from one song's colours to the next.
    fade: f32,
    /// Go on when the plugin isn't on show.
    keep: bool,
    #[serde(default)]
    motion: Option<Motion>,
}

impl Follow {
    fn from(m: &Value) -> Follow {
        Follow { level: m["level"].as_u64().unwrap_or(100).min(100) as u8, fade: m["fade"].as_f64().unwrap_or(2.0).clamp(0.0, 10.0) as f32, keep: m["keep"] == true, motion: Motion::from(&m["move"]) }
    }
}

thread_local! {
    static ART: RefCell<Vec<Rgb>> = const { RefCell::new(vec![]) };
    /// The colours of a movement that ends when the plugin is no longer on show.
    static UNTIL_CLOSED: RefCell<Option<Vec<Rgb>>> = const { RefCell::new(None) };
}

// ---------- what a plugin may ask

/// Colours as "#rrggbb", and a brightness from 0 to 100.
fn colours(v: &Value) -> Option<Vec<Rgb>> {
    let hex = |s: &str| {
        let s = s.strip_prefix('#').filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))?;
        let n = u32::from_str_radix(s, 16).ok()?;
        Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
    };
    let all: Vec<Rgb> = v.as_array()?.iter().map(|c| hex(c.as_str()?)).collect::<Option<_>>()?;
    (1..=5).contains(&all.len()).then_some(all)
}

fn dim(c: &[Rgb], level: u8) -> Vec<Rgb> {
    c.iter().map(|c| c.map(|x| (x as u32 * level.min(100) as u32 / 100) as u8)).collect()
}

fn hexes(c: &[Rgb]) -> Value {
    json!(c.iter().map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}")).collect::<Vec<_>>())
}

/// The fade after a choice, in seconds.
const QUICK: f32 = 0.35;
const LOST: &str = "The monitor’s lights aren’t connected";

pub fn asked(m: &Value, reply: impl FnOnce(Result<String, String>) + Send + 'static) {
    let level = m["level"].as_u64().unwrap_or(100).min(100) as u8;
    let motion = Motion::from(&m["move"]);
    let mut moving = None;
    let (want, follow, says) = match m["do"].as_str().unwrap_or("") {
        "show" => match colours(&m["v"]) {
            Some(c) => {
                let colours = dim(&c, level);
                moving = motion.filter(|_| m["keep"] == true).map(|motion| Moving { colours: colours.clone(), motion });
                (Want::Show(colours, QUICK, motion), None, Value::Null)
            }
            None => return reply(Err("Those colours can't be read".into())),
        },
        "monitor" => (Want::Monitor, None, Value::Null),
        "album" => {
            let f = Follow::from(m);
            let c = ART.with_borrow(|a| a.clone());
            set_follow(Some(f), None);
            if c.is_empty() {
                return reply(Ok("[]".into()));
            }
            (Want::Show(dim(&c, level), QUICK, motion), Some(f), hexes(&c))
        }
        _ => return reply(Err("Lights can't do that".into())),
    };
    set_follow(follow, moving);
    if motion.is_some() && app_moves() {
        // It gets the same settings, and two would pull the lamps back and forth.
        return reply(Ok(says.to_string()));
    }
    let ends = match &want { Want::Show(c, _, Some(_)) if m["keep"] != true => Some(c.clone()), _ => None };
    UNTIL_CLOSED.set(ends);
    send(want, Some(Box::new(move |ok| crate::on_main(move || reply(if ok { Ok(says.to_string()) } else { Err(LOST.into()) })))));
}

fn set_follow(f: Option<Follow>, m: Option<Moving>) {
    if crate::st(|s| {
        let new = s.saved.lights != f || s.saved.moving != m;
        (s.saved.lights, s.saved.moving) = (f, m);
        new
    }) {
        crate::save();
    }
}

/// The plugin isn't on show any more, so nothing may keep running for it unless that was asked for.
pub fn closed() {
    if let Some(c) = UNTIL_CLOSED.take() {
        send(Want::Show(c, 1.0, None), None);
    }
}

/// Ledge has just started: a movement that should go on does.
pub fn resume() {
    if let Some(m) = crate::st(|s| s.saved.moving.clone()).filter(|_| !app_moves()) {
        send(Want::Show(m.colours, QUICK, Some(m.motion)), None);
    }
}

/// Ledge quits. Lamps stay as they are, so they shouldn't stop halfway through a movement.
pub fn quit() {
    let now = UNTIL_CLOSED.take().or_else(|| crate::st(|s| s.saved.moving.clone()).map(|m| m.colours));
    if let Some(c) = now.filter(|_| !app_moves()) {
        let (to, from) = channel();
        send(Want::Show(c, 0.0, None), Some(Box::new(move |_| { let _ = to.send(()); })));
        let _ = from.recv_timeout(Duration::from_millis(400));
    }
}

/// The Evnia Lights app changed the plugin's settings.
pub fn synced(m: &Value) {
    // Its own way of writing the movement down, which is also the page's.
    let mut m = m.clone();
    m["move"] = if m["moves"] == true { json!({ "way": m["way"], "speed": m["speed"] }) } else { Value::Null };
    let moving = (m["mode"] == "color" && m["keep"] == true)
        .then(|| Some(Moving { colours: dim(&colours(&m["colors"])?, m["level"].as_u64().unwrap_or(100).min(100) as u8), motion: Motion::from(&m["move"])? }))
        .flatten();
    set_follow((m["mode"] == "album").then(|| Follow::from(&m)), moving);
}

/// While that app runs, it follows the songs, so the two don't fade against each other.
fn app_runs() -> bool {
    !objc2_app_kit::NSRunningApplication::runningApplicationsWithBundleIdentifier(ns_string!("io.github.goodmancov2.evnia-lights")).is_empty()
}

/// Version 1.1 of that app was the first that moves the colours.
fn app_moves() -> bool {
    objc2_app_kit::NSRunningApplication::runningApplicationsWithBundleIdentifier(ns_string!("io.github.goodmancov2.evnia-lights")).iter().any(|a| {
        let v = a.bundleURL().and_then(|u| NSBundle::bundleWithURL(&u)).and_then(|b| b.objectForInfoDictionaryKey(ns_string!("CFBundleShortVersionString"))).and_then(|v| v.downcast::<NSString>().ok());
        v.is_some_and(|v| !v.to_string().starts_with("1.0"))
    })
}

/// The plugin was removed: the monitor gets its lights back.
pub fn release() {
    set_follow(None, None);
    UNTIL_CLOSED.set(None);
    send(Want::Monitor, None);
}

/// A new song's artwork, as a data URI.
pub fn art(uri: &str) {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let Some(c) = uri.split_once(',').and_then(|(_, b)| STANDARD.decode(b).ok()).and_then(|d| crate::img::pixels(&d)).map(|p| palette(&p)) else { return };
    if ART.replace(c.clone()) == c {
        return;
    }
    let on_show = crate::plugins::lights_on_show();
    if let Some(f) = crate::st(|s| s.saved.lights).filter(|f| (on_show || f.keep && crate::plugins::has_lights()) && !app_runs()) {
        let to = dim(&c, f.level);
        UNTIL_CLOSED.set((f.motion.is_some() && !f.keep).then(|| to.clone()));
        send(Want::Show(to, f.fade, f.motion), None);
    }
    if on_show {
        crate::plugins::tell_album(&hexes(&c));
    }
}

// ---------- colours

/// Up to three clearly different colours that stand out in a picture. Lamps can't show the dark and
/// greyish shades artwork is full of, so those only count when there is nothing else.
fn palette(px: &[Rgb]) -> Vec<Rgb> {
    let mut bins = [([0f32; 3], 0f32); 12];
    for p in px {
        let [r, g, b] = p.map(|x| x as f32 / 255.0);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let d = max - min;
        if max < 0.2 || d / max < 0.25 {
            continue;
        }
        let h = if max == r { ((g - b) / d).rem_euclid(6.0) } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
        let bin = &mut bins[(h * 2.0) as usize % 12];
        let w = d * max.sqrt();
        bin.0.iter_mut().zip([r, g, b]).for_each(|(s, x)| *s += x * w);
        bin.1 += w;
    }
    if bins.iter().map(|b| b.1).sum::<f32>() < px.len() as f32 * 0.015 {
        return vec![[255, 214, 170]];
    }
    let mut order: Vec<usize> = (0..12).collect();
    order.sort_by(|a, b| bins[*b].1.total_cmp(&bins[*a].1));
    let mut picked: Vec<usize> = vec![];
    for i in order {
        let far = picked.iter().all(|p| { let d = p.abs_diff(i); d.min(12 - d) >= 2 });
        if picked.len() < 3 && far && picked.first().is_none_or(|f| bins[i].1 > bins[*f].1 * 0.18) {
            picked.push(i);
        }
    }
    picked
        .into_iter()
        .map(|i| {
            let c = bins[i].0.map(|x| x / bins[i].1);
            let (max, min) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
            // Full brightness, and most of the white taken out.
            c.map(|x| ((x - min * 0.75) / (max - min * 0.75) * 255.0).round() as u8)
        })
        .collect()
}

/// Each lamp's colour, for lamps at `at` from 0 (left) to 1 (right).
fn spread(c: &[Rgb], at: &[f32]) -> Vec<Rgb> {
    at.iter()
        .map(|x| {
            let p = x * (c.len() - 1) as f32;
            let i = (p as usize).min(c.len().saturating_sub(2));
            mix(c[i], c[(i + 1).min(c.len() - 1)], p - i as f32)
        })
        .collect()
}

fn mix(a: Rgb, b: Rgb, k: f32) -> Rgb {
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * k).round() as u8)
}

/// The reports for one picture. The last one makes the lamps show it, all at once.
fn frame(lamps: &[Rgb]) -> Vec<Vec<u8>> {
    let n = lamps.chunks(8).len();
    lamps
        .chunks(8)
        .enumerate()
        .map(|(i, c)| {
            let mut b = vec![0; 51];
            (b[0], b[1], b[2]) = (4, c.len() as u8, (i + 1 == n) as u8);
            for (j, [r, g, bl]) in c.iter().enumerate() {
                b[3 + j * 2..5 + j * 2].copy_from_slice(&((i * 8 + j) as u16).to_le_bytes());
                b[19 + j * 4..23 + j * 4].copy_from_slice(&[*r, *g, *bl, 1]);
            }
            b
        })
        .collect()
}

// ---------- the monitor

fn send(w: Want, done: Option<Done>) {
    static TO: OnceLock<Sender<(Want, Option<Done>)>> = OnceLock::new();
    let _ = TO
        .get_or_init(|| {
            let (to, from) = channel();
            std::thread::spawn(move || work(from));
            to
        })
        .send((w, done));
}

/// Only the newest wish counts: dragging a slider makes them faster than the lamps can follow.
fn work(from: Receiver<(Want, Option<Done>)>) {
    let mut now: Option<Vec<Rgb>> = None;
    // Where the movement is, so changing its speed or colours doesn't start it over.
    let mut t = 0f32;
    let mut next = from.recv().ok();
    while let Some((mut want, done)) = next.take() {
        let mut waiting: Vec<Done> = done.into_iter().collect();
        for (w, d) in from.try_iter() {
            want = w;
            waiting.extend(d);
        }
        let mut lost = false;
        autoreleasepool(|_| {
            let mut answer = |ok| waiting.drain(..).for_each(|d| d(ok));
            let Some(d) = Device::open() else { now = None; lost = true; return answer(false) };
            let Want::Show(c, fade, motion) = &want else { now = None; return answer(d.set(&[6, 1])) };
            let Some(at) = d.lamps().filter(|_| d.set(&[6, 0])) else { now = None; lost = true; return answer(false) };
            let (still, t0) = (spread(c, &at), Instant::now());
            // After the monitor was in charge there is no known colour to fade from.
            let start = now.take().filter(|n| n.len() == at.len());
            let (mut last, mut looked) = (t0, t0);
            loop {
                let k = if start.is_some() && *fade > 0.0 { (t0.elapsed().as_secs_f32() / fade).min(1.0) } else { 1.0 };
                if let Some(m) = motion {
                    // Capped, so nothing jumps after the Mac slept.
                    t = (t + last.elapsed().as_secs_f32().min(0.1) * m.rate()) % 9600.0;
                }
                last = Instant::now();
                let to = motion.map_or_else(|| still.clone(), |m| m.lamps(c, &at, t));
                let lamps: Vec<Rgb> = start.as_ref().filter(|_| k < 1.0).map_or(to.clone(), |s| s.iter().zip(&to).map(|(a, b)| mix(*a, *b, k)).collect());
                if !frame(&lamps).iter().all(|r| d.set(r)) {
                    lost = true;
                    return answer(false);
                }
                now = Some(lamps);
                // Something that moves never gets to the end, so the answer goes out once it is under way.
                if motion.is_some() {
                    answer(true);
                }
                std::thread::sleep(Duration::from_millis(if k < 1.0 { 20 } else { 33 }));
                if motion.is_none() && k >= 1.0 {
                    return answer(true);
                }
                if let Ok(n) = from.try_recv() {
                    next = Some(n);
                    return answer(true);
                }
                // The app was opened meanwhile, and moves them itself.
                if motion.is_some() && looked.elapsed().as_secs() >= 2 {
                    looked = Instant::now();
                    if app_moves() {
                        now = None;
                        return;
                    }
                }
            }
        });
        if next.is_none() {
            // A movement carries on when the monitor comes back.
            next = match &want {
                Want::Show(c, f, Some(m)) if lost => match from.recv_timeout(Duration::from_secs(5)) {
                    Ok(n) => Some(n),
                    Err(RecvTimeoutError::Timeout) => Some((Want::Show(c.clone(), *f, Some(*m)), None)),
                    Err(_) => None,
                },
                _ => from.recv().ok(),
            };
        }
    }
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOHIDManagerCreate(a: *const c_void, options: u32) -> *mut c_void;
    fn IOHIDManagerSetDeviceMatching(m: *mut c_void, d: *const c_void);
    fn IOHIDManagerCopyDevices(m: *mut c_void) -> *const c_void;
    fn IOHIDDeviceOpen(d: *const c_void, options: u32) -> i32;
    fn IOHIDDeviceClose(d: *const c_void, options: u32) -> i32;
    fn IOHIDDeviceSetReport(d: *const c_void, kind: u32, id: isize, b: *const u8, n: isize) -> i32;
    fn IOHIDDeviceGetReport(d: *const c_void, kind: u32, id: isize, b: *mut u8, n: *mut isize) -> i32;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(p: *const c_void);
    fn CFRetain(p: *const c_void) -> *const c_void;
    fn CFSetGetCount(s: *const c_void) -> isize;
    fn CFSetGetValues(s: *const c_void, v: *mut *const c_void);
}
const FEATURE: u32 = 2;

struct Device(*const c_void);

impl Device {
    /// Opened for each change and closed after it, so nothing is held while the lights stay as they are.
    fn open() -> Option<Device> {
        unsafe {
            let m = IOHIDManagerCreate(std::ptr::null(), 0);
            if m.is_null() {
                return None;
            }
            let want: Retained<NSDictionary<NSString, NSNumber>> = NSDictionary::from_slices(
                &[ns_string!("VendorID"), ns_string!("ProductID"), ns_string!("DeviceUsagePage"), ns_string!("DeviceUsage")],
                &[&*NSNumber::new_i32(0x0CF2), &*NSNumber::new_i32(0xB205), &*NSNumber::new_i32(0x59), &*NSNumber::new_i32(1)],
            );
            IOHIDManagerSetDeviceMatching(m, Retained::as_ptr(&want).cast());
            let set = IOHIDManagerCopyDevices(m);
            let mut found = None;
            if !set.is_null() {
                let mut all = vec![std::ptr::null(); CFSetGetCount(set) as usize];
                CFSetGetValues(set, all.as_mut_ptr());
                found = all.first().map(|d| CFRetain(*d));
                CFRelease(set);
            }
            CFRelease(m);
            let d = found?;
            if IOHIDDeviceOpen(d, 0) != 0 {
                CFRelease(d);
                return None;
            }
            Some(Device(d))
        }
    }

    fn set(&self, b: &[u8]) -> bool {
        unsafe { IOHIDDeviceSetReport(self.0, FEATURE, b[0] as isize, b.as_ptr(), b.len() as isize) == 0 }
    }

    fn get(&self, id: u8) -> Option<[u8; 64]> {
        let (mut b, mut n) = ([0; 64], 64);
        (unsafe { IOHIDDeviceGetReport(self.0, FEATURE, id as isize, b.as_mut_ptr(), &mut n) } == 0 && b[0] == id).then_some(b)
    }

    /// How far right each lamp sits, seen from the front. Asked once.
    fn lamps(&self) -> Option<Vec<f32>> {
        static AT: OnceLock<Vec<f32>> = OnceLock::new();
        if AT.get().is_none() {
            let n = u16::from_le_bytes(self.get(1)?[1..3].try_into().unwrap());
            if !(1..=256).contains(&n) {
                return None;
            }
            let x = (0..n)
                .map(|i| {
                    let [a, b] = i.to_le_bytes();
                    let r = self.set(&[2, a, b]).then(|| self.get(3))??;
                    (r[1..3] == [a, b]).then(|| u32::from_le_bytes(r[3..7].try_into().unwrap()) as f32)
                })
                .collect::<Option<Vec<f32>>>()?;
            let (lo, hi) = x.iter().fold((f32::MAX, 0f32), |(l, h), x| (l.min(*x), h.max(*x)));
            let _ = AT.set(x.iter().map(|x| (x - lo) / (hi - lo).max(1.0)).collect());
        }
        AT.get().cloned()
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            IOHIDDeviceClose(self.0, 0);
            CFRelease(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_colours() {
        assert_eq!(colours(&json!(["#ff8000", "#000000"])), Some(vec![[255, 128, 0], [0, 0, 0]]));
        for bad in [json!([]), json!("#ff8000"), json!(["ff8000"]), json!(["#ff800"]), json!(["#+f8000"]), json!([1]), json!(vec!["#ffffff"; 6]), json!(["#éaaaa"])] {
            assert_eq!(colours(&bad), None, "{bad}");
        }
        assert_eq!(dim(&[[200, 100, 0]], 50), [[100, 50, 0]]);
    }

    #[test]
    fn frames() {
        let lamps: Vec<Rgb> = (0..34).map(|i| [i, 0, 9]).collect();
        let f = frame(&lamps);
        assert!(f.len() == 5 && f.iter().all(|r| r.len() == 51 && r[0] == 4));
        assert_eq!(f.iter().map(|r| (r[1], r[2])).collect::<Vec<_>>(), [(8, 0), (8, 0), (8, 0), (8, 0), (2, 1)]);
        assert_eq!((f[4][3], f[4][5], &f[4][23..27]), (32, 33, &[33, 0, 9, 1][..]));
        assert_eq!(spread(&[[0, 0, 0], [100, 0, 0], [0, 200, 0]], &[0.0, 0.25, 0.5, 1.0]), [[0, 0, 0], [50, 0, 0], [100, 0, 0], [0, 200, 0]]);
        assert_eq!(spread(&[[1, 2, 3]], &[0.0, 1.0]), [[1, 2, 3]; 2]);
    }

    /// Needs the monitor: cargo test real_monitor -- --ignored --nocapture
    #[test]
    #[ignore]
    fn fades_on_the_real_monitor() {
        let sleep = |ms| std::thread::sleep(Duration::from_millis(ms));
        send(Want::Show(vec![[200, 0, 0]], 0.0, None), None);
        sleep(500);
        let d = Device::open().expect("the monitor");
        send(Want::Show(vec![[0, 0, 200]], 2.0, None), None);
        let seen: Vec<u8> = (0..6).map(|_| { sleep(400); d.get(4).map_or(0, |b| b[21]) }).collect();
        println!("blue: {seen:?}");
        send(Want::Monitor, None);
        sleep(200);
        assert!(seen.is_sorted() && (20..70).contains(&seen[0]) && seen[5] == 200, "{seen:?}");
    }

    /// Needs the monitor: cargo test moves_on_the_real -- --ignored --nocapture
    #[test]
    #[ignore]
    fn moves_on_the_real_monitor() {
        for way in [Way::Drift, Way::Wave, Way::Breathe, Way::Flicker] {
            let (to, done) = channel();
            send(Want::Show(vec![[255, 45, 85], [255, 122, 0], [255, 196, 0]], 0.3, Some(Motion { way, speed: 70 })), Some(Box::new(move |ok| { let _ = to.send(ok); })));
            assert_eq!(done.recv_timeout(Duration::from_secs(2)), Ok(true));
            let d = Device::open().expect("the monitor");
            let seen: Vec<[u8; 3]> = (0..8).map(|_| { std::thread::sleep(Duration::from_millis(350)); d.get(4).map_or([0; 3], |b| b[19..22].try_into().unwrap()) }).collect();
            println!("{way:?}: {seen:?}");
        }
        send(Want::Show(vec![[255, 45, 85], [255, 122, 0], [255, 196, 0]], 0.5, None), None);
        std::thread::sleep(Duration::from_millis(700));
        std::thread::sleep(Duration::from_millis(200));
    }

    #[test]
    fn movement() {
        let at: Vec<f32> = (0..34).map(|i| i as f32 / 33.0).collect();
        let c = [[255, 45, 85], [255, 122, 0], [255, 196, 0]];
        for way in [Way::Drift, Way::Wave, Way::Breathe, Way::Flicker] {
            let m = Motion { way, speed: 100 };
            assert!(m.rate() <= 4.0);
            let mut seen = m.lamps(&c, &at, 0.0);
            let (first, mut most) = (seen.clone(), 0);
            // A minute at full speed: no lamp ever jumps from one picture to the next.
            for i in 1..1800 {
                let l = m.lamps(&c, &at, i as f32 * 0.033 * m.rate());
                most = most.max(l.iter().zip(&seen).flat_map(|(a, b)| (0..3).map(move |i| a[i].abs_diff(b[i]))).max().unwrap());
                seen = l;
            }
            assert!(most < 60 && first != m.lamps(&c, &at, 1.0), "{way:?} {most}");
            for one in [[[255, 26, 16]], [[255, 255, 255]]] {
                assert_ne!(m.lamps(&one, &at, 0.0), m.lamps(&one, &at, 1.3), "{way:?} shows with one colour");
            }
        }
        assert_eq!(Motion::from(&json!({"way": "drift", "speed": 900})), Some(Motion { way: Way::Drift, speed: 100 }));
        assert!(Motion::from(&json!({"way": "strobe"})).is_none() && Motion::from(&Value::Null).is_none());
        // Settings saved by 0.8 still load.
        assert!(serde_json::from_str::<Follow>(r#"{"level":80,"fade":2.0,"keep":true}"#).unwrap().motion.is_none());
    }

    #[test]
    fn artwork_colours() {
        let px = |c: Rgb, n| vec![c; n];
        // Mostly black with some orange and blue.
        let c = palette(&[px([5, 5, 5], 400), px([200, 90, 10], 100), px([20, 40, 160], 76)].concat());
        assert!(c.len() == 2 && c[0][0] == 255 && c[0][2] < 20 && c[1][2] == 255, "{c:?}");
        assert_eq!(palette(&px([90, 90, 90], 576)), [[255, 214, 170]]);
        assert_eq!(palette(&[]).len(), 1);
    }
}
