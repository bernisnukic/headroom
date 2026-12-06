//! RAM history in the application's Dock icon. The monitor supplies samples on
//! the AppKit thread, including while its window is closed.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use cocoa::foundation::{NSPoint, NSRect, NSSize};
use objc::runtime::Object;
use objc::{class, msg_send, sel, sel_impl};

use crate::collect::MemInfo;

type Id = *mut Object;

const HISTORY: Duration = Duration::from_secs(120);
const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);
const ICON_SIZE: f64 = 128.0;
const LEFT: f64 = 18.0;
const RIGHT: f64 = 110.0;
const BOTTOM: f64 = 25.0;
const TOP: f64 = 100.0;

#[derive(Default)]
pub struct RamDockIcon {
    samples: VecDeque<(Instant, f64)>,
}

impl RamDockIcon {
    pub fn sample(&mut self, mem: &MemInfo) {
        if mem.total == 0 {
            return;
        }
        let now = Instant::now();
        if self
            .samples
            .back()
            .is_some_and(|(at, _)| now - *at < SAMPLE_INTERVAL)
        {
            return;
        }
        self.samples
            .push_back((now, mem.used() as f64 / mem.total as f64));
        while self
            .samples
            .front()
            .is_some_and(|(at, _)| now - *at > HISTORY)
        {
            self.samples.pop_front();
        }
        objc::rc::autoreleasepool(|| unsafe { self.draw(now) });
    }

    unsafe fn draw(&self, now: Instant) {
        unsafe {
            let app: Id = msg_send![class!(NSApplication), sharedApplication];
            let image: Id = msg_send![class!(NSImage), alloc];
            let image: Id = msg_send![image, initWithSize: NSSize::new(ICON_SIZE, ICON_SIZE)];
            let _: () = msg_send![image, lockFocus];

            let card = rect(5.0, 5.0, 118.0, 118.0);
            let background: Id = msg_send![class!(NSBezierPath), bezierPathWithRoundedRect: card xRadius: 26.0f64 yRadius: 26.0f64];
            let _: () = msg_send![color(0.055, 0.09, 0.13, 1.0), setFill];
            let _: () = msg_send![background, fill];
            let _: () = msg_send![color(0.27, 0.35, 0.43, 1.0), setStroke];
            let _: () = msg_send![background, setLineWidth: 2.0f64];
            let _: () = msg_send![background, stroke];

            let grid: Id = msg_send![class!(NSBezierPath), bezierPath];
            for fraction in [0.0, 0.5, 1.0] {
                let y = BOTTOM + fraction * (TOP - BOTTOM);
                let _: () = msg_send![grid, moveToPoint: NSPoint::new(LEFT, y)];
                let _: () = msg_send![grid, lineToPoint: NSPoint::new(RIGHT, y)];
            }
            let _: () = msg_send![color(0.24, 0.32, 0.39, 1.0), setStroke];
            let _: () = msg_send![grid, setLineWidth: 1.5f64];
            let _: () = msg_send![grid, stroke];

            self.draw_history(now);

            let _: () = msg_send![image, unlockFocus];
            let _: () = msg_send![app, setApplicationIconImage: image];
            let _: () = msg_send![image, release];
        }
    }

    unsafe fn draw_history(&self, now: Instant) {
        unsafe {
            let mut points = self.samples.iter().map(|(at, used)| {
                let age = (now - *at).as_secs_f64() / HISTORY.as_secs_f64();
                NSPoint::new(RIGHT - age * (RIGHT - LEFT), BOTTOM + used * (TOP - BOTTOM))
            });
            let Some(first) = points.next() else { return };
            let line: Id = msg_send![class!(NSBezierPath), bezierPath];
            let _: () = msg_send![line, moveToPoint: first];
            let mut last = first;
            for point in points {
                let _: () = msg_send![line, lineToPoint: point];
                last = point;
            }

            let accent = color(0.38, 0.95, 0.70, 1.0);
            let _: () = msg_send![accent, setStroke];
            let _: () = msg_send![line, setLineWidth: 3.5f64];
            let _: () = msg_send![line, setLineCapStyle: 1isize]; // NSRoundLineCapStyle
            let _: () = msg_send![line, setLineJoinStyle: 1isize]; // NSRoundLineJoinStyle
            let _: () = msg_send![line, stroke];

            let dot: Id = msg_send![class!(NSBezierPath), bezierPathWithOvalInRect: rect(last.x - 3.5, last.y - 3.5, 7.0, 7.0)];
            let _: () = msg_send![accent, setFill];
            let _: () = msg_send![dot, fill];
        }
    }
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

unsafe fn color(red: f64, green: f64, blue: f64, alpha: f64) -> Id {
    unsafe {
        msg_send![class!(NSColor), colorWithSRGBRed: red green: green blue: blue alpha: alpha]
    }
}
