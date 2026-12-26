//! The black shape. The window never moves or resizes: its content is masked by a vector
//! outline. Motion is worked out ahead of time as a set of outlines (a spring for the
//! size, plus travelling ripples along the edge) and handed to Core Animation, which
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
pub const WIN_W: f64 = 1000.0;
pub const WIN_H: f64 = 740.0;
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
}

/// w, h, gap, radius, and how open it is (0 to 1, for the hairline and shadow).
type Vals = [f64; 5];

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
        let (mut x, mut v) = ([0.0; 5], [0.0; 5]);
        for i in 0..5 {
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

/// A wave that starts where the pointer crossed the edge and runs out both ways.
#[derive(Clone, Copy)]
struct Ripple {
    start: f64,
    /// Distance along the outline from the middle of the bottom edge.
    at: f64,
    size: f64,
}

const RIPPLE_LIFE: f64 = 0.9;

impl Ripple {
    /// Outward push on the edge, in points.
    fn push(&self, s: f64, now: f64) -> f64 {
        let t = now - self.start;
        if !(0.0..RIPPLE_LIFE).contains(&t) {
            return 0.0;
        }
        let front = (s - self.at).abs() - 420.0 * t;
        let swell = 1.0 - (-t / 0.035).exp();
        // Reaches exactly zero at the end of its life.
        let fade = (-t / 0.24).exp() * (1.0 - (t / RIPPLE_LIFE).powi(4));
        self.size * swell * fade * (front * 2.0 * PI / 120.0).cos() * (-(front / 52.0).powi(2)).exp()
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
/// points, so any two outlines can be interpolated.
fn contour(notch: bool, v: &Vals) -> Vec<Point> {
    let [w, h, gap, radius, _] = *v;
    let (mid, top) = (WIN_W / 2.0, WIN_H - OVER - gap);
    let (x0, bottom) = (mid - w / 2.0, top - h);
    let r = radius.clamp(0.0, (h / 2.0).min(w / 2.0));
    let still = |x, y| Point { x, y, nx: 0.0, ny: 0.0 };
    let mut half = Vec::with_capacity(80);

    let side_top = if notch {
        half.push(still(x0 - EAR, WIN_H));
        for i in 0..=8 {
            let a = PI / 2.0 * (1.0 - i as f64 / 8.0);
            half.push(still(x0 - EAR + EAR * a.cos(), top - EAR + EAR * a.sin()));
        }
        top - EAR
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
        let y = side_end + r * a.sin();
        half.push(Point { x: x0 + r + r * a.cos(), y, nx: a.cos() * hold(y), ny: a.sin() * hold(y) });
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

fn outline(notch: bool, v: &Vals, ripples: &[Ripple], now: f64) -> CFRetained<CGMutablePath> {
    let c = contour(notch, v);
    let dist = if ripples.is_empty() { vec![0.0; c.len()] } else { distances(&c) };
    let path = CGMutablePath::new();
    for (i, p) in c.iter().enumerate() {
        let d: f64 = ripples.iter().map(|r| r.push(dist[i], now)).sum();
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
    notch: bool,
    spring: Spring,
    ripples: Vec<Ripple>,
}

pub struct Layers {
    mask: Retained<CAShapeLayer>,
    edge: Retained<CAShapeLayer>,
    shadow: Retained<CALayer>,
    motion: RefCell<Motion>,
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

        let v = [190.0, 30.0, 0.0, 10.0, 0.0];
        let spring = Spring { start: 0.0, from: v, speed: [0.0; 5], to: v, omega: 20.0, zeta: 0.9 };
        Layers { mask, edge, shadow, motion: RefCell::new(Motion { notch: true, spring, ripples: vec![] }) }
    }

    /// Moves to a new shape, carrying on from the current position and speed.
    pub fn morph(&self, s: Shape, open: bool, animate: bool, calm: bool) {
        let now = CACurrentMediaTime();
        let to = [s.w, s.h, s.gap, s.radius, if open { 1.0 } else { 0.0 }];
        {
            let mut m = self.motion.borrow_mut();
            let (from, speed) = if animate { m.spring.at(now) } else { (to, [0.0; 5]) };
            let (omega, zeta) = match (calm, open) {
                (true, _) => (70.0, 0.99),
                (_, true) => (19.0, 0.86), // opens with the slightest overshoot
                _ => (24.0, 0.98),
            };
            m.notch = s.notch;
            m.spring = Spring { start: now, from, speed, to, omega, zeta };
        }
        self.play(now);
    }

    /// Starts a ripple at the edge nearest to `p` (window coordinates).
    pub fn ripple(&self, p: CGPoint, size: f64) {
        let now = CACurrentMediaTime();
        {
            let mut m = self.motion.borrow_mut();
            m.ripples.retain(|r| now - r.start < RIPPLE_LIFE);
            if m.ripples.len() >= 3 {
                return;
            }
            let c = contour(m.notch, &m.spring.at(now).0);
            let near = |q: &Point| (q.x - p.x).hypot(q.y - p.y);
            let i = (0..c.len()).min_by(|a, b| near(&c[*a]).total_cmp(&near(&c[*b]))).unwrap_or(0);
            let at = distances(&c)[i];
            m.ripples.push(Ripple { start: now, at, size });
        }
        self.play(now);
    }

    fn play(&self, now: f64) {
        let mut m = self.motion.borrow_mut();
        m.ripples.retain(|r| now - r.start < RIPPLE_LIFE);
        let end = m.ripples.iter().map(|r| r.start + RIPPLE_LIFE).fold(m.spring.ends(), f64::max);
        let steps = ((end - now) * RATE).ceil().max(1.0) as usize;
        let rest = outline(m.notch, &m.spring.to, &[], end);
        let rest: &CGPath = &rest;
        let open = m.spring.to[4] as f32;

        let (mut paths, mut fades, mut shades) = (vec![], vec![], vec![]);
        if end > now {
            for i in 0..=steps {
                let t = now + (end - now) * i as f64 / steps as f64;
                let v = if i == steps { m.spring.to } else { m.spring.at(t).0 };
                let p = outline(m.notch, &v, &m.ripples, t);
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
    (CGPoint::new((WIN_W - s.w) / 2.0, WIN_H - OVER - s.gap - s.h), CGSize::new(s.w, s.h))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOSED: Vals = [190.0, 30.0, 0.0, 10.0, 0.0];
    const OPEN: Vals = [620.0, 204.0, 0.0, 28.0, 1.0];

    #[test]
    fn outlines_always_match_up() {
        let n = contour(true, &CLOSED).len();
        for v in [CLOSED, OPEN, [860.0, 600.0, 0.0, 28.0, 1.0], [96.0, 30.0, 10.0, 15.0, 0.0]] {
            for notch in [true, false] {
                let c = contour(notch, &v);
                assert_eq!(c.len(), n);
                assert!(c.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
                // Mirror image, and the lowest point is the bottom edge.
                assert!((c[0].x + c[n - 1].x - WIN_W).abs() < 1e-6);
                let low = c.iter().map(|p| p.y).fold(f64::MAX, f64::min);
                assert!((low - (WIN_H - OVER - v[2] - v[1])).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn spring_starts_and_settles() {
        let s = Spring { start: 5.0, from: CLOSED, speed: [30.0; 5], to: OPEN, omega: 19.0, zeta: 0.86 };
        let (x, v) = s.at(5.0);
        assert!((x[0] - 190.0).abs() < 1e-9 && (v[0] - 30.0).abs() < 1e-6);
        let end = s.at(s.ends()).0;
        assert!((end[0] - 620.0).abs() < 0.5);
        // Barely overshoots.
        let peak = (0..200).map(|i| s.at(5.0 + i as f64 / 200.0).0[0]).fold(0.0, f64::max);
        assert!(peak < 625.0, "{peak}");
    }

    #[test]
    fn ripple_is_subtle_and_ends() {
        let r = Ripple { start: 0.0, at: 0.0, size: 3.0 };
        assert_eq!(r.push(0.0, 0.0), 0.0);
        assert!(r.push(0.0, RIPPLE_LIFE - 0.001).abs() < 0.01);
        for i in 0..900 {
            for s in -40..40 {
                assert!(r.push(s as f64 * 10.0, i as f64 / 1000.0).abs() <= 3.0);
            }
        }
    }
}
