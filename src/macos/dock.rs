//! CPU, RAM and GPU history in the Dock icon. The monitor supplies samples on
//! the AppKit thread, including while its window is closed.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use cocoa::foundation::{NSPoint, NSRect, NSSize};
use objc::{class, msg_send, sel, sel_impl};

use crate::collect::Snapshot;
use crate::palette::{Id, chart_color, srgb};
use crate::settings::BarItem;

const HISTORY: Duration = Duration::from_secs(120);
const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);
const ICON_SIZE: f64 = 128.0;
const LEFT: f64 = 18.0;
const RIGHT: f64 = 110.0;
const BASELINES: [f64; 3] = [84.0, 52.0, 20.0];
const ROW_HEIGHT: f64 = 21.0;

struct Sample {
    at: Instant,
    values: [Option<f64>; 3],
}

#[derive(Default)]
pub struct DockIcon {
    samples: VecDeque<Sample>,
}

impl DockIcon {
    pub fn sample(&mut self, snapshot: &Snapshot) {
        let now = Instant::now();
        if self
            .samples
            .back()
            .is_some_and(|sample| now - sample.at < SAMPLE_INTERVAL)
        {
            return;
        }
        self.samples.push_back(Sample {
            at: now,
            values: BarItem::ALL.map(|item| snapshot.metric_percent(item)),
        });
        while self
            .samples
            .front()
            .is_some_and(|sample| now - sample.at > HISTORY)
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
            let _: () = msg_send![srgb(0.055, 0.09, 0.13), setFill];
            let _: () = msg_send![background, fill];
            let _: () = msg_send![srgb(0.27, 0.35, 0.43), setStroke];
            let _: () = msg_send![background, setLineWidth: 2.0f64];
            let _: () = msg_send![background, stroke];

            let grid: Id = msg_send![class!(NSBezierPath), bezierPath];
            for y in BASELINES {
                let _: () = msg_send![grid, moveToPoint: NSPoint::new(LEFT, y)];
                let _: () = msg_send![grid, lineToPoint: NSPoint::new(RIGHT, y)];
            }
            let _: () = msg_send![srgb(0.24, 0.32, 0.39), setStroke];
            let _: () = msg_send![grid, setLineWidth: 1.5f64];
            let _: () = msg_send![grid, stroke];

            for (row, item) in BarItem::ALL.into_iter().enumerate() {
                self.draw_row(now, row, item);
            }

            let _: () = msg_send![image, unlockFocus];
            let _: () = msg_send![app, setApplicationIconImage: image];
            let _: () = msg_send![image, release];
        }
    }

    unsafe fn draw_row(&self, now: Instant, row: usize, item: BarItem) {
        unsafe {
            let line: Id = msg_send![class!(NSBezierPath), bezierPath];
            let mut last = None;
            for sample in &self.samples {
                let Some(value) = sample.values[row] else {
                    last = None;
                    continue;
                };
                let age = (now - sample.at).as_secs_f64() / HISTORY.as_secs_f64();
                let point = NSPoint::new(
                    RIGHT - age * (RIGHT - LEFT),
                    BASELINES[row] + value.clamp(0.0, 100.0) / 100.0 * ROW_HEIGHT,
                );
                if last.is_some() {
                    let _: () = msg_send![line, lineToPoint: point];
                } else {
                    let _: () = msg_send![line, moveToPoint: point];
                }
                last = Some(point);
            }

            let accent = chart_color(item);
            let _: () = msg_send![accent, setStroke];
            let _: () = msg_send![line, setLineWidth: 3.5f64];
            let _: () = msg_send![line, setLineCapStyle: 1isize]; // NSRoundLineCapStyle
            let _: () = msg_send![line, setLineJoinStyle: 1isize]; // NSRoundLineJoinStyle
            let _: () = msg_send![line, stroke];

            if let Some(last) = last {
                let dot: Id = msg_send![class!(NSBezierPath), bezierPathWithOvalInRect: rect(last.x - 3.0, last.y - 3.0, 6.0, 6.0)];
                let _: () = msg_send![accent, setFill];
                let _: () = msg_send![dot, fill];
            }
        }
    }
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}
