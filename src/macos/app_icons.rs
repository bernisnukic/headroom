use std::sync::Arc;

use cocoa::appkit::NSImage;
use cocoa::base::{NO, id, nil};
use cocoa::foundation::{NSPoint, NSRect, NSSize, NSString};
use core_graphics::base::{kCGBitmapByteOrder32Big, kCGImageAlphaPremultipliedLast};
use core_graphics::color_space::CGColorSpace;
use core_graphics::context::{CGContext, CGInterpolationQuality};
use foreign_types::ForeignType;
use gpui::RenderImage;
use image::RgbaImage;
use objc::rc::autoreleasepool;
use objc::{class, msg_send, sel, sel_impl};

use super::{ICON_PIXELS, render_icon};
use crate::collect::{app_bundle, executable_path};

pub(super) struct Loader;

impl Loader {
    pub(super) fn new() -> Self {
        Self
    }

    pub(super) fn load(&mut self, _: &str, pids: &[i32]) -> Option<(i32, Arc<RenderImage>)> {
        let (pid, path) = pids.iter().find_map(|&pid| {
            let path = executable_path(pid)?;
            app_bundle(&path)?;
            Some((pid, path))
        })?;
        let bundle = app_bundle(&path)?;
        autoreleasepool(|| bundle_icon(bundle)).map(|image| (pid, image))
    }
}

fn bundle_icon(path: &str) -> Option<Arc<RenderImage>> {
    let edge = ICON_PIXELS as usize;
    let mut bitmap = CGContext::create_bitmap_context(
        None,
        edge,
        edge,
        8,
        edge * 4,
        &CGColorSpace::create_device_rgb(),
        kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big,
    );
    bitmap.set_interpolation_quality(CGInterpolationQuality::CGInterpolationQualityHigh);

    // NSWorkspace can look up icons off the main thread. Draw into a
    // thread-local bitmap context so AppKit picks the representation for it.
    unsafe {
        let path: id = NSString::alloc(nil).init_str(path);
        let workspace: id = msg_send![class!(NSWorkspace), sharedWorkspace];
        let icon: id = msg_send![workspace, iconForFile: path];
        let _: () = msg_send![path, release];
        if icon.is_null() {
            return None;
        }
        let context: id = msg_send![class!(NSGraphicsContext),
            graphicsContextWithCGContext: bitmap.as_ptr() flipped: NO];
        let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
        let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: context];
        let size = f64::from(ICON_PIXELS);
        icon.drawInRect_(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size, size)));
        let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
    }

    let image = RgbaImage::from_raw(ICON_PIXELS, ICON_PIXELS, bitmap.data().to_vec())?;
    Some(render_icon(image, true))
}
