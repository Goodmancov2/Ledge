//! The black shape. The window never moves or resizes: its content is masked by a vector
//! outline. Motion is worked out ahead of time as a set of outlines (a spring for the
//! size, plus a soft rise where the pointer enters) and handed to Core Animation, which
//! plays it in the render server at the display's full refresh rate. A busy main thread
//! can't make it stutter.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSView;
use objc2_core_foundation::{CFRetained, CGPoint, CGSize};
use objc2_core_graphics::{CGColor, CGMutablePath, CGPath};
use objc2_foundation::{ns_string, NSArray, NSNumber, NSString};
use objc2_quartz_core::*;
use std::cell::RefCell;
use std::f64::consts::PI;

/// Window size: the largest open shape plus room for its shadow.
pub const WIN_W: f64 = 1120.0;
pub const WIN_H: f64 = 880.0;
/// How far the window reaches past the top of the screen, so no edge can show there.
pub const OVER: f64 = 8.0;
/// Size of the outward curves where the notch meets the top of the screen.
const EAR: f64 = 10.0;

/// Outlines per second. Core Animation interpolates between them.
const RATE: f64 = 120.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shape {
    pub notch: bool,
    pub w: f64,
    pub h: f64,
    /// Distance below the top of the screen (pill only).
    pub gap: f64,
    pub radius: f64,
    /// Middle of the shape, measured from the middle of the window.
    pub off: f64,
    /// A soft drop hanging from the bottom edge: how far down, and where from the middle of the window.
    pub bump: (f64, f64),
}

/// The tray under the closed shape while it is being adjusted.
pub const TRAY: CGSize = CGSize { width: 456.0, height: 104.0 };

const N: usize = 9;
/// w, h, gap, radius, how open it is (0 to 1, for the hairline and shadow),
/// how much of a pill it is (0 = notch, 1 = pill), the sideways offset, and the bump.
type Vals = [f64; N];

/// A damped spring from any position and speed to a target.
#[derive(Clone, Copy)]
struct Spring {
    start: f64,
    from: Vals,
    speed: Vals,
    to: Vals,
    omega: f64,
    zeta: f64,
}

impl Spring {
    fn at(&self, now: f64) -> (Vals, Vals) {
        let t = (now - self.start).max(0.0);
        let decay = self.zeta * self.omega;
        let wd = self.omega * (1.0 - self.zeta * self.zeta).sqrt();
        let (e, s, c) = ((-decay * t).exp(), (wd * t).sin(), (wd * t).cos());
        let (mut x, mut v) = ([0.0; N], [0.0; N]);
        for i in 0..N {
            let a = self.from[i] - self.to[i];
            let b = (self.speed[i] + decay * a) / wd;
            x[i] = self.to[i] + e * (a * c + b * s);
            v[i] = e * ((b * wd - decay * a) * c - (a * wd + decay * b) * s);
        }
        (x, v)
    }

    fn ends(&self) -> f64 {
        self.start + 8.0 / (self.zeta * self.omega)
    }
}

/// A wide, soft rise where the pointer crossed the edge. It stays put and settles back.
#[derive(Clone, Copy)]
struct Swell {
    start: f64,
    /// Distance along the outline from the middle of the bottom edge.
    at: f64,
    size: f64,
}

const SWELL_LIFE: f64 = 0.9;
/// Half-width of the rise, in points.
const SWELL_WIDTH: f64 = 90.0;

impl Swell {
    /// Outward push on the edge, in points.
    fn push(&self, s: f64, now: f64) -> f64 {
        let t = (now - self.start) / SWELL_LIFE;
        if !(0.0..1.0).contains(&t) {
            return 0.0;
        }
        // Up quickly, down slowly, starting and ending at rest.
        let rise = (PI * t.powf(0.55)).sin().powi(2);
        self.size * rise * (-((s - self.at) / SWELL_WIDTH).powi(2)).exp()
    }
}

#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
    /// Outward direction, scaled to 0 near the top so the edge stays anchored there.
    nx: f64,
    ny: f64,
}

/// The outline from top left, round the bottom, to top right. Always the same number of
/// points, so any two outlines can be interpolated. Between notch and pill the top
/// narrows to a neck and lets go, like a drop leaving a tap.
fn contour(v: &Vals) -> Vec<Point> {
    let mut c = plain(v);
    let (w, mid, drop, at) = (v[0], WIN_W / 2.0 + v[6], v[7], WIN_W / 2.0 + v[8]);
    if drop.abs() > 0.01 && w > 0.0 {
        for p in &mut c {
            // Fades out toward the sides, so the ends stay on the screen's edge.
            let side = 1.0 - ((p.x - mid) / (w / 2.0)).powi(4);
            p.y -= drop * side.max(0.0) * (-((p.x - at) / (w * 0.2)).powi(2)).exp();
        }
    }
    c
}

fn plain(v: &Vals) -> Vec<Point> {
    let p = v[5].clamp(0.0, 1.0);
    if p <= 0.0 || p >= 1.0 {
        return outline_of(p < 0.5, v);
    }
    let (a, b) = (outline_of(true, v), outline_of(false, v));
    let (mid, n) = (WIN_W / 2.0 + v[6], a.len());
    let pinch = 0.5 * (p * PI).sin();
    a.iter()
        .zip(&b)
        .enumerate()
        .map(|(i, (a, b))| {
            let mix = |a: f64, b: f64| a + (b - a) * p;
            let mut x = mix(a.x, b.x);
            // Only the top few points form the neck, fading out so the shoulders stay round.
            let near_top = 1.0 - i.min(n - 1 - i) as f64 / 9.0;
            if near_top > 0.0 {
                x += (mid - x) * pinch * near_top * near_top;
            }
            Point { x, y: mix(a.y, b.y), nx: mix(a.nx, b.nx), ny: mix(a.ny, b.ny) }
        })
        .collect()
}

fn outline_of(notch: bool, v: &Vals) -> Vec<Point> {
    let [w, h, gap, radius, open, _, off, ..] = *v;
    let h = h.max(0.0);
    // Almost hidden, the notch is shorter than its usual curves.
    let ear = EAR.min(h * 0.5);
    let (mid, top) = (WIN_W / 2.0 + off, WIN_H - OVER - gap);
    let (x0, bottom) = (mid - w / 2.0, top - h);
    let r = radius.clamp(0.0, (h / 2.0).min(w / 2.0));
    // Open corners curve in gradually, like Apple's, rather than as plain quarter circles.
    let curve = 2.0 / (2.0 + 0.5 * open.clamp(0.0, 1.0));
    let still = |x, y| Point { x, y, nx: 0.0, ny: 0.0 };
    let mut half = Vec::with_capacity(80);

    let side_top = if notch {
        half.push(still(x0 - ear, WIN_H));
        for i in 0..=8 {
            let a = PI / 2.0 * (1.0 - i as f64 / 8.0);
            half.push(still(x0 - ear + ear * a.cos(), top - ear + ear * a.sin()));
        }
        top - ear
    } else {
        half.push(still(x0 + r, top));
        for i in 0..=8 {
            let a = PI / 2.0 * (1.0 + i as f64 / 8.0);
            half.push(still(x0 + r + r * a.cos(), top - r + r * a.sin()));
        }
        top - r
    };
    let hold = |y: f64| ((top - y) / 60.0).clamp(0.0, 1.0);
    let side_end = (bottom + r).min(side_top);
    for i in 1..16 {
        let y = side_top + (side_end - side_top) * i as f64 / 16.0;
        half.push(Point { x: x0, y, nx: -hold(y), ny: 0.0 });
    }
    for i in 0..=16 {
        let a = PI + PI / 2.0 * i as f64 / 16.0;
        let y = side_end - r * (-a.sin()).max(0.0).powf(curve);
        half.push(Point { x: x0 + r - r * (-a.cos()).max(0.0).powf(curve), y, nx: a.cos() * hold(y), ny: a.sin() * hold(y) });
    }
    for i in 1..=40 {
        let x = x0 + r + (mid - x0 - r) * i as f64 / 40.0;
        half.push(Point { x, y: bottom, nx: 0.0, ny: -hold(bottom) });
    }
    let mirrored: Vec<Point> = half.iter().rev().skip(1).map(|p| Point { x: 2.0 * mid - p.x, nx: -p.nx, ..*p }).collect();
    half.extend(mirrored);
    half
}

/// Distance of each point along the outline, measured from the middle.
fn distances(c: &[Point]) -> Vec<f64> {
    let mut total = 0.0;
    let mut out = Vec::with_capacity(c.len());
    for (i, p) in c.iter().enumerate() {
        if i > 0 {
            total += (p.x - c[i - 1].x).hypot(p.y - c[i - 1].y);
        }
        out.push(total);
    }
    out.iter().map(|d| d - total / 2.0).collect()
}

fn outline(v: &Vals, swells: &[Swell], now: f64) -> CFRetained<CGMutablePath> {
    let c = contour(v);
    let dist = if swells.is_empty() { vec![0.0; c.len()] } else { distances(&c) };
    let path = CGMutablePath::new();
    for (i, p) in c.iter().enumerate() {
        let d: f64 = swells.iter().map(|r| r.push(dist[i], now)).sum();
        let (x, y) = (p.x + p.nx * d, p.y + p.ny * d);
        unsafe {
            if i == 0 {
                CGMutablePath::move_to_point(Some(&path), std::ptr::null(), x, y);
            } else {
                CGMutablePath::add_line_to_point(Some(&path), std::ptr::null(), x, y);
            }
        }
    }
    CGMutablePath::close_subpath(Some(&path));
    path
}

struct Motion {
    spring: Spring,
    swells: Vec<Swell>,
}

pub struct Layers {
    mask: Retained<CAShapeLayer>,
    edge: Retained<CAShapeLayer>,
    shadow: Retained<CALayer>,
    motion: RefCell<Motion>,
    tray: Retained<CALayer>,
    tray_edge: Retained<CALayer>,
}

impl Layers {
    /// `host` holds the shadow; `clip` holds the content and is cut to the shape.
    pub fn new(host: &NSView, clip: &NSView, scale: f64) -> Self {
        host.setWantsLayer(true);
        clip.setWantsLayer(true);
        let (host, clip) = (host.layer().expect("layer-backed"), clip.layer().expect("layer-backed"));
        let black = CGColor::new_generic_gray(0.0, 1.0);
        clip.setBackgroundColor(Some(&black));

        let mask = CAShapeLayer::new();
        mask.setContentsScale(scale);
        unsafe { clip.setMask(Some(&mask)) };

        // A hairline so the open dock reads against dark windows. The mask hides its outer half.
        let edge = CAShapeLayer::new();
        edge.setContentsScale(scale);
        edge.setFillColor(None);
        edge.setStrokeColor(Some(&CGColor::new_generic_gray(1.0, 0.14)));
        edge.setLineWidth(2.0);
        edge.setZPosition(10.0);
        clip.addSublayer(&edge);

        let shadow = CALayer::new();
        shadow.setShadowColor(Some(&black));
        shadow.setShadowRadius(20.0);
        shadow.setShadowOffset(CGSize::new(0.0, -8.0));
        host.insertSublayer_atIndex(&shadow, 0);

        // The tray is a second hole in the mask, with its own hairline.
        let tray = CALayer::new();
        tray.setBackgroundColor(Some(&black));
        let tray_edge = CALayer::new();
        tray_edge.setBorderColor(Some(&CGColor::new_generic_gray(1.0, 0.14)));
        tray_edge.setBorderWidth(1.0);
        tray_edge.setZPosition(10.0);
        for l in [&tray, &tray_edge] {
            l.setCornerRadius(28.0);
            l.setCornerCurve(unsafe { kCACornerCurveContinuous });
            l.setOpacity(0.0);
        }
        mask.addSublayer(&tray);
        clip.addSublayer(&tray_edge);

        let v = [190.0, 30.0, 0.0, 10.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let spring = Spring { start: 0.0, from: v, speed: [0.0; N], to: v, omega: 20.0, zeta: 0.9 };
        Layers { mask, edge, shadow, motion: RefCell::new(Motion { spring, swells: vec![] }), tray, tray_edge }
    }

    /// Moves to a new shape, carrying on from the current position and speed.
    /// `pace` is the spring's (frequency, damping), if not the usual one.
    pub fn morph(&self, s: Shape, open: bool, animate: bool, calm: bool, pace: Option<(f64, f64)>) {
        let now = CACurrentMediaTime();
        let to = [s.w, s.h, s.gap, s.radius, if open { 1.0 } else { 0.0 }, if s.notch { 0.0 } else { 1.0 }, s.off, s.bump.0, s.bump.1];
        {
            let mut m = self.motion.borrow_mut();
            if !animate && m.spring.to == to {
                return; // only the window moved; let any animation finish
            }
            let (from, speed) = if animate { m.spring.at(now) } else { (to, [0.0; N]) };
            let (omega, zeta) = match (calm, open) {
                (true, _) => (70.0, 0.99),
                _ if pace.is_some() => pace.unwrap_or_default(),
                // Changing between notch and pill is slower and springier.
                _ if (from[5] - to[5]).abs() > 0.02 => (14.0, 0.68),
                (_, true) => (19.0, 0.86), // opens with the slightest overshoot
                _ => (24.0, 0.98),
            };
            m.spring = Spring { start: now, from, speed, to, omega, zeta };
        }
        self.play(now);
    }

    /// A quick pulse, to say it has been picked up.
    pub fn pulse(&self) {
        let now = CACurrentMediaTime();
        {
            let mut m = self.motion.borrow_mut();
            let (from, mut speed) = m.spring.at(now);
            let to = m.spring.to;
            speed[0] += (to[0] * 3.0).min(700.0);
            speed[1] += (to[1] * 4.0).min(300.0);
            m.spring = Spring { start: now, from, speed, to, omega: 17.0, zeta: 0.55 };
        }
        self.play(now);
    }

    /// Raises the edge nearest to `p` (window coordinates).
    pub fn swell(&self, p: CGPoint, size: f64) {
        let now = CACurrentMediaTime();
        {
            let mut m = self.motion.borrow_mut();
            m.swells.retain(|r| now - r.start < SWELL_LIFE);
            if m.swells.len() >= 3 {
                return;
            }
            let c = contour(&m.spring.at(now).0);
            let near = |q: &Point| (q.x - p.x).hypot(q.y - p.y);
            let i = (0..c.len()).min_by(|a, b| near(&c[*a]).total_cmp(&near(&c[*b]))).unwrap_or(0);
            let at = distances(&c)[i];
            m.swells.push(Swell { start: now, at, size });
        }
        self.play(now);
    }

    /// Shows the tray with its top middle at (`off` from the window's middle, `down` from its top).
    pub fn tray(&self, at: Option<(f64, f64)>, calm: bool) {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        for l in [&self.tray, &self.tray_edge] {
            if let Some((off, down)) = at {
                let o = CGPoint::new(WIN_W / 2.0 + off - TRAY.width / 2.0, WIN_H - down - TRAY.height);
                l.setFrame(objc2_core_foundation::CGRect::new(o, TRAY));
            }
            let (was, to) = (l.opacity(), if at.is_some() { 1.0f32 } else { 0.0 });
            if was == to {
                continue;
            }
            l.setOpacity(to);
            let run = |key: &NSString, from: f64, to: f64| {
                let a = CASpringAnimation::animationWithKeyPath(Some(key));
                a.setMass(1.0);
                a.setStiffness(300.0);
                a.setDamping(26.0);
                a.setDuration(a.settlingDuration());
                unsafe {
                    a.setFromValue(Some(&NSNumber::new_f64(from)));
                    a.setToValue(Some(&NSNumber::new_f64(to)));
                }
                a.setPreferredFrameRateRange(CAFrameRateRange { minimum: 80.0, maximum: 240.0, preferred: 240.0 });
                l.addAnimation_forKey(&a, Some(key));
            };
            run(ns_string!("opacity"), was as f64, to as f64);
            if to > 0.0 && !calm {
                run(ns_string!("transform.scale"), 0.8, 1.0);
                run(ns_string!("transform.translation.y"), 28.0, 0.0);
            }
        }
        CATransaction::commit();
    }

    fn play(&self, now: f64) {
        let mut m = self.motion.borrow_mut();
        m.swells.retain(|r| now - r.start < SWELL_LIFE);
        let end = m.swells.iter().map(|r| r.start + SWELL_LIFE).fold(m.spring.ends(), f64::max);
        let steps = ((end - now) * RATE).ceil().max(1.0) as usize;
        let rest = outline(&m.spring.to, &[], end);
        let rest: &CGPath = &rest;
        let open = m.spring.to[4] as f32;

        let (mut paths, mut fades, mut shades) = (vec![], vec![], vec![]);
        if end > now {
            for i in 0..=steps {
                let t = now + (end - now) * i as f64 / steps as f64;
                let v = if i == steps { m.spring.to } else { m.spring.at(t).0 };
                let p = outline(&v, &m.swells, t);
                // Core Animation takes CGPaths as plain objects.
                let p: Retained<AnyObject> = unsafe { Retained::retain(CFRetained::as_ptr(&p).as_ptr().cast()) }.expect("path");
                paths.push(p);
                fades.push(NSNumber::new_f64(v[4].clamp(0.0, 1.0)));
                shades.push(NSNumber::new_f64(v[4].clamp(0.0, 1.0) * 0.55));
            }
        }

        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.mask.setPath(Some(rest));
        self.edge.setPath(Some(rest));
        self.edge.setOpacity(open);
        self.shadow.setShadowPath(Some(rest));
        self.shadow.setShadowOpacity(open * 0.55);
        if !paths.is_empty() {
            let run = |l: &CALayer, key: &NSString, values: &NSArray| {
                let a = CAKeyframeAnimation::animationWithKeyPath(Some(key));
                unsafe { a.setValues(Some(values)) };
                a.setCalculationMode(unsafe { kCAAnimationLinear });
                a.setDuration(end - now);
                a.setPreferredFrameRateRange(CAFrameRateRange { minimum: 80.0, maximum: 240.0, preferred: 240.0 });
                l.addAnimation_forKey(&a, Some(key));
            };
            let paths = NSArray::from_retained_slice(&paths);
            let fades = NSArray::from_retained_slice(&fades);
            let shades = NSArray::from_retained_slice(&shades);
            run(&self.mask, ns_string!("path"), &paths);
            run(&self.edge, ns_string!("path"), &paths);
            run(&self.shadow, ns_string!("shadowPath"), &paths);
            run(&self.edge, ns_string!("opacity"), unsafe { fades.cast_unchecked() });
            run(&self.shadow, ns_string!("shadowOpacity"), unsafe { shades.cast_unchecked() });
        }
        CATransaction::commit();
        // Hand it over now rather than after whatever else this turn does.
        CATransaction::flush();
    }
}

/// The shape's rectangle in window coordinates.
pub fn rect(s: Shape) -> (CGPoint, CGSize) {
    (CGPoint::new((WIN_W - s.w) / 2.0 + s.off, WIN_H - OVER - s.gap - s.h), CGSize::new(s.w, s.h))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOSED: Vals = [190.0, 30.0, 0.0, 10.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    const OPEN: Vals = [620.0, 204.0, 0.0, 28.0, 1.0, 0.0, 0.0, 0.0, 0.0];

    #[test]
    fn hidden_leaves_nothing_on_the_screen() {
        let edge = WIN_H - OVER;
        let low = |v: &Vals| contour(v).iter().map(|p| p.y).fold(f64::MAX, f64::min);
        for pill in [0.0, 1.0] {
            assert!(low(&[190.0, 0.0, 0.0, 10.0, 0.0, pill, 40.0, 0.0, 0.0]) >= edge - 1e-9);
        }
        // A sliver is no taller than asked, and the bump hangs where the pointer is, not at the ends.
        assert!((low(&[190.0, 5.0, 0.0, 10.0, 0.0, 0.0, 0.0, 0.0, 0.0]) - (edge - 5.0)).abs() < 1e-6);
        let c = contour(&[190.0, 2.0, 0.0, 10.0, 0.0, 0.0, 0.0, 12.0, 30.0]);
        let tip = c.iter().min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        assert!((tip.x - WIN_W / 2.0 - 30.0).abs() < 6.0 && tip.y > edge - 14.1 && tip.y < edge - 12.0, "{} {}", tip.x, tip.y);
        assert!(c.iter().all(|p| (p.x - WIN_W / 2.0).abs() < 94.0 || p.y >= edge - 2.5));
    }

    #[test]
    fn outlines_always_match_up() {
        let n = contour(&CLOSED).len();
        for v in [CLOSED, OPEN, [1032.0, 720.0, 0.0, 28.0, 1.0, 0.0, 0.0, 0.0, 0.0], [96.0, 30.0, 10.0, 15.0, 0.0, 1.0, -300.0, 0.0, 0.0]] {
            for p in [0.0, 0.001, 0.3, 0.5, 0.999, 1.0, 1.1] {
                let mut v = v;
                v[5] = p;
                let c = contour(&v);
                assert_eq!(c.len(), n);
                assert!(c.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
                // Mirror image, left of right, and the lowest point is the bottom edge.
                assert!((c[0].x + c[n - 1].x - WIN_W - 2.0 * v[6]).abs() < 1e-6);
                assert!(c[..n / 2].iter().all(|q| q.x <= WIN_W / 2.0 + v[6] + 1e-6));
                let low = c.iter().map(|p| p.y).fold(f64::MAX, f64::min);
                assert!((low - (WIN_H - OVER - v[2] - v[1])).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn notch_becomes_pill_without_a_jump() {
        let at = |p: f64| contour(&[190.0, 30.0, 10.0 * p, 10.0 + 5.0 * p, 0.0, p, 0.0, 0.0, 0.0]);
        for i in 0..200 {
            let (a, b) = (at(i as f64 / 200.0), at((i + 1) as f64 / 200.0));
            assert!(a.iter().zip(&b).all(|(a, b)| (a.x - b.x).hypot(a.y - b.y) < 2.0), "step {i}");
        }
    }

    #[test]
    fn spring_starts_and_settles() {
        let s = Spring { start: 5.0, from: CLOSED, speed: [30.0; N], to: OPEN, omega: 19.0, zeta: 0.86 };
        let (x, v) = s.at(5.0);
        assert!((x[0] - 190.0).abs() < 1e-9 && (v[0] - 30.0).abs() < 1e-6);
        let end = s.at(s.ends()).0;
        assert!((end[0] - 620.0).abs() < 0.5);
        // Barely overshoots.
        let peak = (0..200).map(|i| s.at(5.0 + i as f64 / 200.0).0[0]).fold(0.0, f64::max);
        assert!(peak < 625.0, "{peak}");
    }

    #[test]
    fn swell_only_rises_and_ends() {
        let r = Swell { start: 0.0, at: 0.0, size: 3.0 };
        assert_eq!(r.push(0.0, 0.0), 0.0);
        assert!(r.push(0.0, SWELL_LIFE - 0.001).abs() < 0.01);
        for i in 0..900 {
            for s in -40..40 {
                assert!((0.0..=3.0).contains(&r.push(s as f64 * 10.0, i as f64 / 1000.0)));
            }
        }
    }
}
