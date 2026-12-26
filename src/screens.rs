//! The connected displays.

use objc2::MainThreadMarker;
use objc2_app_kit::{NSScreen, NSStatusBar};
use objc2_core_graphics::{CGDisplayModelNumber, CGDisplaySerialNumber, CGDisplayVendorNumber};
use objc2_foundation::{ns_string, NSNumber, NSRect};

#[derive(Clone, PartialEq, Debug)]
pub struct Screen {
    pub id: u32,
    /// Stays the same when the display is unplugged and comes back.
    pub key: String,
    pub name: String,
    pub frame: NSRect,
    pub scale: f64,
    /// Menu bar height.
    pub bar: f64,
    /// Width and height of a real notch, or 0.
    pub notch: f64,
    pub inset: f64,
}

/// All displays, the one with the menu bar first.
pub fn list(mtm: MainThreadMarker) -> Vec<Screen> {
    let mut out: Vec<Screen> = vec![];
    for s in NSScreen::screens(mtm).iter() {
        let id = s
            .deviceDescription()
            .objectForKey(ns_string!("NSScreenNumber"))
            .and_then(|n| n.downcast::<NSNumber>().ok())
            .map_or(0, |n| n.unsignedIntValue());
        let (f, v) = (s.frame(), s.visibleFrame());
        let bar = f.origin.y + f.size.height - v.origin.y - v.size.height;
        let inset = s.safeAreaInsets().top;
        let mut key = format!("{}-{}-{}", CGDisplayVendorNumber(id), CGDisplayModelNumber(id), CGDisplaySerialNumber(id));
        // Two identical displays can report the same numbers.
        let twins = out.iter().filter(|o| o.key.starts_with(&key)).count();
        if twins > 0 {
            key += &format!("#{}", twins + 1);
        }
        out.push(Screen {
            id,
            key,
            name: s.localizedName().to_string(),
            frame: f,
            scale: s.backingScaleFactor(),
            bar: if bar < 20.0 { NSStatusBar::systemStatusBar().thickness() } else { bar },
            notch: if inset > 0.0 { f.size.width - s.auxiliaryTopLeftArea().size.width - s.auxiliaryTopRightArea().size.width } else { 0.0 },
            inset,
        });
    }
    // Tests can split one display into two side by side.
    #[cfg(debug_assertions)]
    if std::env::var_os("LEDGE_SPLIT").is_some() && out.len() == 1 {
        let mut b = out[0].clone();
        out[0].frame.size.width /= 2.0;
        b.frame = out[0].frame;
        b.frame.origin.x += b.frame.size.width;
        (b.id, b.key, b.name) = (b.id + 1000, b.key + "#2", "Second half".into());
        out.push(b);
    }
    out
}
