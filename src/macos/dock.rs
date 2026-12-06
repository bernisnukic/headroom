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
const ICON_INSET: f64 = 12.0;
const CARD_SIZE: f64 = ICON_SIZE - 2.0 * ICON_INSET;
const CORNER_RADIUS: f64 = 22.0;
const LEFT: f64 = 24.0;
const RIGHT: f64 = 104.0;
const BOTTOM: f64 = 27.0;
const TOP: f64 = 101.0;
// AppKit paints later traces over earlier ones where their paths or dots overlap.
const DRAW_ORDER: [BarItem; 3] = [BarItem::Ram, BarItem::Gpu, BarItem::Cpu];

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
            values: DRAW_ORDER.map(|item| snapshot.metric_percent(item)),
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

            let card = rect(ICON_INSET, ICON_INSET, CARD_SIZE, CARD_SIZE);
            let background: Id = msg_send![class!(NSBezierPath), bezierPathWithRoundedRect: card xRadius: CORNER_RADIUS yRadius: CORNER_RADIUS];
            let _: () = msg_send![srgb(0.055, 0.09, 0.13), setFill];
            let _: () = msg_send![background, fill];

            let grid: Id = msg_send![class!(NSBezierPath), bezierPath];
            for percent in [0.0, 50.0, 100.0] {
                let y = y_for_percent(percent);
                let _: () = msg_send![grid, moveToPoint: NSPoint::new(LEFT, y)];
                let _: () = msg_send![grid, lineToPoint: NSPoint::new(RIGHT, y)];
            }
            let _: () = msg_send![srgb(0.24, 0.32, 0.39), setStroke];
            let _: () = msg_send![grid, setLineWidth: 1.5f64];
            let _: () = msg_send![grid, stroke];

            for (index, item) in DRAW_ORDER.into_iter().enumerate() {
                self.draw_trace(now, index, item);
            }

            let _: () = msg_send![image, unlockFocus];
            let _: () = msg_send![app, setApplicationIconImage: image];
            let _: () = msg_send![image, release];
        }
    }

    unsafe fn draw_trace(&self, now: Instant, index: usize, item: BarItem) {
        unsafe {
            let line: Id = msg_send![class!(NSBezierPath), bezierPath];
            // Fill the portion of the chart before the oldest reading with its value.
            let mut last = self
                .samples
                .front()
                .and_then(|sample| sample.values[index])
                .map(|value| NSPoint::new(LEFT, y_for_percent(value)));
            if let Some(point) = last {
                let _: () = msg_send![line, moveToPoint: point];
            }
            for sample in &self.samples {
                let Some(value) = sample.values[index] else {
                    last = None;
                    continue;
                };
                let age = (now - sample.at).as_secs_f64() / HISTORY.as_secs_f64();
                let point = NSPoint::new(RIGHT - age * (RIGHT - LEFT), y_for_percent(value));
                if last.is_some() {
                    let _: () = msg_send![line, lineToPoint: point];
                } else {
                    let _: () = msg_send![line, moveToPoint: point];
                }
                last = Some(point);
            }

            let accent = chart_color(item);
            let _: () = msg_send![accent, setStroke];
            let _: () = msg_send![line, setLineWidth: 3.0f64];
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

fn y_for_percent(percent: f64) -> f64 {
    BOTTOM + percent.clamp(0.0, 100.0) / 100.0 * (TOP - BOTTOM)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_uses_the_same_full_height_scale_for_every_trace() {
        assert_eq!(y_for_percent(0.0), BOTTOM);
        assert_eq!(y_for_percent(50.0), (BOTTOM + TOP) / 2.0);
        assert_eq!(y_for_percent(100.0), TOP);
        assert!(((y_for_percent(9.0) - BOTTOM) / (TOP - BOTTOM) - 0.09).abs() < f64::EPSILON);
    }
}
