use block::ConcreteBlock;
use objc::runtime::{BOOL, Object, YES};
use objc::{class, msg_send, sel, sel_impl};

use crate::settings::BarItem;

pub type Id = *mut Object;

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSAppearanceNameAqua: Id;
    static NSAppearanceNameDarkAqua: Id;
}

fn accent(item: BarItem, light_background: bool) -> (f64, f64, f64) {
    match (item, light_background) {
        (BarItem::Cpu, false) => (0.39, 0.70, 0.99),
        (BarItem::Ram, false) => (0.38, 0.95, 0.70),
        (BarItem::Gpu, false) => (0.99, 0.42, 0.47),
        (BarItem::Cpu, true) => (0.09, 0.32, 0.63),
        (BarItem::Ram, true) => (0.04, 0.40, 0.27),
        (BarItem::Gpu, true) => (0.64, 0.15, 0.19),
    }
}

pub unsafe fn srgb(red: f64, green: f64, blue: f64) -> Id {
    unsafe {
        msg_send![class!(NSColor), colorWithSRGBRed: red green: green blue: blue alpha: 1.0f64]
    }
}

pub unsafe fn chart_color(item: BarItem) -> Id {
    let (red, green, blue) = accent(item, false);
    unsafe { srgb(red, green, blue) }
}

/// Keep the same hue in the menu bar, with darker shades for light mode.
pub unsafe fn menu_color(item: BarItem) -> Id {
    unsafe {
        let provider = ConcreteBlock::new(move |appearance: Id| {
            let names = [NSAppearanceNameAqua, NSAppearanceNameDarkAqua];
            let appearances: Id =
                msg_send![class!(NSArray), arrayWithObjects: names.as_ptr() count: names.len()];
            let matched: Id = msg_send![appearance, bestMatchFromAppearancesWithNames: appearances];
            let light: BOOL = msg_send![matched, isEqualToString: NSAppearanceNameAqua];
            let (red, green, blue) = accent(item, light == YES);
            srgb(red, green, blue)
        })
        .copy();
        let name: Id = std::ptr::null_mut();
        msg_send![class!(NSColor), colorWithName: name dynamicProvider: &*provider as *const _]
    }
}
