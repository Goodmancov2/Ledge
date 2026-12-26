use base64::Engine;
use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_app_kit::*;
use objc2_foundation::*;

/// Scales an image to fit `max` pixels and returns it as a PNG data URI.
fn thumb(im: &NSImage, max: f64) -> Option<String> {
    let png = unsafe { small(im, max)?.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png.to_vec())))
}

pub fn to_png(d: &[u8]) -> Option<Vec<u8>> {
    let rep = NSBitmapImageRep::imageRepWithData(&NSData::with_bytes(d))?;
    Some(unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?.to_vec())
}

/// The colours of an image shrunk to 24 pixels.
pub fn pixels(d: &[u8]) -> Option<Vec<[u8; 3]>> {
    let rep = small(&*NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(d))?, 24.0)?;
    let (row, data) = (rep.bytesPerRow() as usize, rep.bitmapData());
    if data.is_null() {
        return None;
    }
    let (w, h) = (rep.pixelsWide() as usize, rep.pixelsHigh() as usize);
    let b = unsafe { std::slice::from_raw_parts(data, row * h) };
    Some((0..h).flat_map(|y| (0..w).map(move |x| y * row + x * 4)).map(|i| [b[i], b[i + 1], b[i + 2]]).collect())
}

fn small(im: &NSImage, max: f64) -> Option<Retained<NSBitmapImageRep>> {
    let s = im.size();
    if s.width <= 0.0 || s.height <= 0.0 {
        return None;
    }
    let k = max / s.width.max(s.height);
    let (w, h) = ((s.width * k).round().max(1.0), (s.height * k).round().max(1.0));
    unsafe {
        let rep = NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), w as isize, h as isize, 8, 4, true, false, NSDeviceRGBColorSpace, 0, 0,
        )?;
        let ctx = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&ctx));
        im.drawInRect(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, h)));
        NSGraphicsContext::restoreGraphicsState_class();
        Some(rep)
    }
}

pub fn thumb_from_data(d: &[u8], max: f64) -> Option<String> {
    thumb(&*NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(d))?, max)
}

/// Full-size preview: (data URI, pixel width, pixel height).
pub fn full(d: &[u8], png: bool) -> Option<(String, isize, isize)> {
    let im = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(d))?;
    let rep = im.representations().firstObject()?;
    let (w, h) = (rep.pixelsWide(), rep.pixelsHigh());
    let uri = if png && d.len() < 6_000_000 {
        format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(d))
    } else {
        thumb(&im, (w.max(h) as f64).min(1600.0))?
    };
    Some((uri, w, h))
}

/// A preview for image files, the Finder icon for everything else.
pub fn thumb_from_file(path: &str, max: f64) -> Option<String> {
    let p = NSString::from_str(path);
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    let small = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() < 30_000_000);
    if small && ["png", "jpg", "jpeg", "gif", "heic", "webp", "tiff", "bmp"].contains(&ext.as_str()) {
        let im: Option<Retained<NSImage>> = NSImage::initWithContentsOfFile(NSImage::alloc(), &p);
        if let Some(t) = im.and_then(|i| thumb(&i, max)) {
            return Some(t);
        }
    }
    thumb(&NSWorkspace::sharedWorkspace().iconForFile(&p), max)
}

/// Renders the SF Symbols the UI uses; it draws them as masks, so only alpha matters.
pub fn symbols() -> serde_json::Value {
    const NAMES: [(&str, &str); 45] = [
        ("music", "music.note"), ("tray", "tray"), ("clipboard", "list.clipboard"), ("timer", "timer"), ("controls", "switch.2"),
        ("gear", "gearshape"), ("pin", "pin"), ("pinned", "pin.fill"), ("x", "xmark"), ("prev", "backward.fill"),
        ("next", "forward.fill"), ("back10", "gobackward.10"), ("on10", "goforward.10"), ("play", "play.fill"), ("pause", "pause.fill"), ("search", "magnifyingglass"),
        ("awake", "cup.and.saucer.fill"), ("mute", "speaker.slash.fill"), ("volume", "speaker.wave.2.fill"),
        ("dark", "circle.lefthalf.filled"), ("shot", "camera.viewfinder"), ("color", "eyedropper"), ("sleep", "moon.fill"),
        ("alarm", "alarm"), ("text", "text.alignleft"), ("file", "doc"), ("calendar", "calendar"), ("airdrop", "square.and.arrow.up"),
        ("trash", "trash"), ("refresh", "arrow.clockwise"), ("bolt", "bolt.fill"), ("home", "house"), ("minus", "minus"), ("dot", "circle.fill"), ("dockup", "arrow.up.to.line"), ("expand", "chevron.compact.down"), ("collapse", "chevron.compact.up"),
        ("live", "pianokeys"), ("start", "backward.end.fill"), ("record", "circle.fill"), ("loop", "repeat"), ("metronome", "metronome"),
        ("undo", "arrow.uturn.backward"), ("redo", "arrow.uturn.forward"), ("plus", "plus"),
    ];
    let cfg = NSImageSymbolConfiguration::configurationWithPointSize_weight(40.0, unsafe { NSFontWeightMedium });
    let mut out = serde_json::Map::new();
    for (key, name) in NAMES {
        let uri = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)
            .and_then(|i| i.imageWithSymbolConfiguration(&cfg))
            .and_then(|i| thumb(&i, 72.0));
        match uri {
            Some(u) => {
                out.insert(key.into(), u.into());
            }
            None => eprintln!("ledge: missing symbol {name}"),
        }
    }
    out.into()
}
