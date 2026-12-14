use std::collections::HashMap;
use std::sync::Arc;

use gpui::{App, RenderImage};
use image::{Frame, RgbaImage};

use crate::{Tab, collect::Snapshot};

#[cfg_attr(target_os = "linux", path = "linux/app_icons.rs")]
#[cfg_attr(target_os = "macos", path = "macos/app_icons.rs")]
mod platform;

pub const APP_ROWS: usize = 20;
const ICON_PIXELS: u32 = 48;

#[derive(Clone)]
struct Entry {
    pid: i32,
    image: Option<Arc<RenderImage>>,
}

/// One thumbnail per displayed app. Missing icons are cached too.
#[derive(Clone, Default)]
pub struct AppIcons(HashMap<String, Entry>);

impl AppIcons {
    pub fn get(&self, name: &str) -> Option<Arc<RenderImage>> {
        self.0.get(name)?.image.clone()
    }

    pub fn updated(&self, snap: &Snapshot, tab: Tab) -> Self {
        match tab {
            Tab::Memory => self.load(
                snap.apps
                    .iter()
                    .map(|app| (app.name.as_str(), app.pids.as_slice())),
            ),
            Tab::Cpu if !snap.cpu.measuring_apps => self.load(
                snap.cpu
                    .apps
                    .iter()
                    .map(|app| (app.name.as_str(), app.pids.as_slice())),
            ),
            Tab::Gpu if !snap.gpu.measuring && !snap.gpu.devices.is_empty() => self.load(
                snap.gpu
                    .apps
                    .iter()
                    .map(|app| (app.name.as_str(), app.pids.as_slice())),
            ),
            _ => Self::default(),
        }
    }

    fn load<'a>(&self, rows: impl Iterator<Item = (&'a str, &'a [i32])>) -> Self {
        let mut loader = None;
        let entries = rows.take(APP_ROWS).filter_map(|(name, pids)| {
            let first_pid = *pids.first()?;
            let entry = self
                .0
                .get(name)
                .filter(|entry| pids.contains(&entry.pid))
                .cloned()
                .unwrap_or_else(|| {
                    let loader = loader.get_or_insert_with(platform::Loader::new);
                    match loader.load(name, pids) {
                        Some((pid, image)) => Entry {
                            pid,
                            image: Some(image),
                        },
                        None => Entry {
                            pid: first_pid,
                            image: None,
                        },
                    }
                });
            Some((name.to_owned(), entry))
        });
        Self(entries.collect())
    }

    pub fn replace(&mut self, next: Self, cx: &mut App) {
        let previous = std::mem::replace(self, next);
        for (name, entry) in previous.0 {
            if let Some(image) = entry.image
                && self.0.get(&name).and_then(|current| current.image.as_ref()) != Some(&image)
            {
                cx.drop_image(image, None);
            }
        }
    }
}

fn render_icon(mut image: RgbaImage, premultiplied: bool) -> Arc<RenderImage> {
    // Both platform renderers produce RGBA. GPUI's atlas expects straight BGRA.
    for pixel in image.pixels_mut() {
        let pixel = &mut pixel.0;
        let alpha = u32::from(pixel[3]);
        if premultiplied && alpha > 0 && alpha < 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
        pixel.swap(0, 2);
    }
    Arc::new(RenderImage::new([Frame::new(image)]))
}
