//! Optional black rounded corners on every display, above all apps. Each corner is its own
//! small click-through window, so nothing covers the rest of the screen.

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_core_graphics::{CGColor, CGMutablePath};
use objc2_foundation::*;
use objc2_quartz_core::CAShapeLayer;
use std::cell::RefCell;

/// How square the curve is: 2 is a circle, a little more gives Apple's smoother corner.
const CURVE: f64 = 2.5;

thread_local! {
    static WINDOWS: RefCell<Vec<Retained<NSWindow>>> = const { RefCell::new(Vec::new()) };
    static SHOWN: RefCell<(Vec<NSRect>, f64)> = const { RefCell::new((Vec::new(), 0.0)) };
}

/// Points of the piece to paint in an `r` by `r` box, for the corner at (right, top).
fn piece(r: f64, right: bool, top: bool) -> Vec<(f64, f64)> {
    let mut pts = vec![(0.0, r)];
    for i in 0..=32 {
        let a = std::f64::consts::FRAC_PI_2 * i as f64 / 32.0;
        // Curve round the centre at (r, 0), from the side edge to the top edge.
        pts.push((r - r * a.cos().max(0.0).powf(2.0 / CURVE), r * a.sin().powf(2.0 / CURVE)));
    }
    pts.iter().map(|&(x, y)| (if right { r - x } else { x }, if top { y } else { r - y })).collect()
}

/// Shows corners of this radius, or none for 0. Cheap to call when nothing changed.
pub fn update(radius: f64) {
    let mtm = MainThreadMarker::new().expect("main thread");
    let screens = if radius > 0.0 { NSScreen::screens(mtm).iter().map(|s| s.frame()).collect() } else { vec![] };
    if SHOWN.with_borrow(|s| s.0 == screens && s.1 == radius) {
        return;
    }
    SHOWN.set((screens.clone(), radius));
    let mut wins = WINDOWS.take();
    while wins.len() > screens.len() * 4 {
        wins.pop().unwrap().orderOut(None);
    }
    while wins.len() < screens.len() * 4 {
        wins.push(window(mtm));
    }
    for (n, w) in wins.iter().enumerate() {
        let (f, right, top) = (screens[n / 4], n % 2 == 1, n % 4 > 1);
        let x = f.origin.x + if right { f.size.width - radius } else { 0.0 };
        let y = f.origin.y + if top { f.size.height - radius } else { 0.0 };
        w.setFrame_display(NSRect::new(NSPoint::new(x, y), NSSize::new(radius, radius)), true);
        let path = CGMutablePath::new();
        unsafe {
            for (i, (x, y)) in piece(radius, right, top).into_iter().enumerate() {
                if i == 0 {
                    CGMutablePath::move_to_point(Some(&path), std::ptr::null(), x, y);
                } else {
                    CGMutablePath::add_line_to_point(Some(&path), std::ptr::null(), x, y);
                }
            }
        }
        CGMutablePath::close_subpath(Some(&path));
        let view = w.contentView().expect("content view");
        let layer = CAShapeLayer::new();
        layer.setContentsScale(w.backingScaleFactor());
        layer.setFillColor(Some(&CGColor::new_generic_gray(0.0, 1.0)));
        layer.setPath(Some(&path));
        view.setWantsLayer(true);
        let root = view.layer().expect("layer-backed");
        unsafe { root.setSublayers(Some(&NSArray::from_slice(&[&**layer]))) };
        w.orderFrontRegardless();
    }
    WINDOWS.set(wins);
}

fn window(mtm: MainThreadMarker) -> Retained<NSWindow> {
    let r = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(20.0, 20.0));
    let w = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm), r, NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered, false,
        )
    };
    unsafe { w.setReleasedWhenClosed(false) };
    w.setOpaque(false);
    w.setBackgroundColor(Some(&NSColor::clearColor()));
    w.setHasShadow(false);
    w.setIgnoresMouseEvents(true);
    w.setHidesOnDeactivate(false);
    w.setLevel(NSScreenSaverWindowLevel + 1);
    w.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_hug_their_corner() {
        for (right, top) in [(false, false), (true, false), (false, true), (true, true)] {
            let p = piece(20.0, right, top);
            assert!(p.iter().all(|&(x, y)| (0.0..=20.0).contains(&x) && (0.0..=20.0).contains(&y)));
            assert_eq!(p[0], (if right { 20.0 } else { 0.0 }, if top { 20.0 } else { 0.0 }));
            // The curve never reaches past halfway to the middle of the box.
            let far = p[1..].iter().map(|&(x, y)| (if right { 20.0 - x } else { x }).min(if top { 20.0 - y } else { y }));
            assert!(far.fold(0.0, f64::max) < 10.0);
        }
    }
}
