use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use freedesktop_desktop_entry::{
    DesktopEntry, Iter, default_paths, find_app_by_id, unicase::Ascii,
};
use gpui::RenderImage;
use image::{ImageFormat, ImageReader, Limits, Rgba, RgbaImage};
use resvg::{tiny_skia, usvg};

use super::{ICON_PIXELS, render_icon};

pub(super) struct Loader {
    entries: Vec<DesktopEntry>,
}

impl Loader {
    pub(super) fn new() -> Self {
        let paths = default_paths().chain([PathBuf::from("/var/lib/snapd/desktop/applications")]);
        let mut seen = HashSet::new();
        let entries = Iter::new(paths)
            .entries(Some(&[] as &[&str]))
            .filter(|entry| seen.insert(entry.id().to_owned()))
            .filter(|entry| {
                !entry.hidden() && entry.type_() == Some("Application") && entry.icon().is_some()
            })
            .collect();
        Self { entries }
    }

    pub(super) fn load(&mut self, name: &str, pids: &[i32]) -> Option<(i32, Arc<RenderImage>)> {
        let (pid, executable) = pids
            .iter()
            .find_map(|&pid| {
                let path = fs::read_link(format!("/proc/{pid}/exe")).ok()?;
                Some((pid, path))
            })
            .unwrap_or((*pids.first()?, PathBuf::new()));

        let entry = executable
            .to_str()
            .and_then(|path| find_app_by_id(&self.entries, Ascii::new(path)))
            .or_else(|| find_app_by_id(&self.entries, Ascii::new(name)))
            .or_else(|| {
                let basename = executable.file_name()?;
                self.entries.iter().find(|entry| {
                    // Exec may contain a full, quoted path while /proc reports
                    // the target of an executable symlink.
                    entry
                        .parse_exec()
                        .ok()
                        .and_then(|args| {
                            let command = Path::new(args.first()?);
                            Some(
                                command.file_name()? == basename
                                    || command.is_absolute()
                                        && command.canonicalize().ok().as_ref()
                                            == Some(&executable),
                            )
                        })
                        .unwrap_or(false)
                })
            })?;
        let path = icon_path(entry.icon()?)?;
        load_thumbnail(&path).map(|image| (pid, image))
    }
}

fn icon_path(icon: &str) -> Option<PathBuf> {
    let path = Path::new(icon);
    if path.is_absolute() {
        return Some(path.to_owned());
    }
    static THEME: OnceLock<String> = OnceLock::new();
    let theme = THEME
        .get_or_init(|| freedesktop_icons::default_theme_gtk().unwrap_or_else(|| "hicolor".into()));
    freedesktop_icons::lookup(icon)
        .with_theme(theme)
        .with_size(ICON_PIXELS as u16)
        .find()
}

fn load_thumbnail(path: &Path) -> Option<Arc<RenderImage>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    // Theme assets are small, and a bad desktop entry should never make a
    // refresh spend time reading a device or processing a large source image.
    const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        return None;
    }

    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
    {
        let mut source = Vec::new();
        file.take(MAX_FILE_BYTES).read_to_end(&mut source).ok()?;
        return svg_thumbnail(&source);
    }

    let mut source = BufReader::new(file);
    let format = ImageReader::new(&mut source)
        .with_guessed_format()
        .ok()?
        .format()?;
    if format == ImageFormat::Png {
        if let Some(bitmap) = png_thumbnail(&mut source) {
            return Some(render_icon(bitmap, false));
        }
        source.rewind().ok()?;
    }

    let mut reader = ImageReader::with_format(source, format);
    let mut limits = Limits::default();
    // Interlaced PNGs and other raster formats use a bounded full decode.
    limits.max_image_width = Some(512);
    limits.max_image_height = Some(512);
    limits.max_alloc = Some(4 * 1024 * 1024);
    reader.limits(limits);
    let mut bitmap = reader.decode().ok()?;
    if bitmap.width() > ICON_PIXELS || bitmap.height() > ICON_PIXELS {
        bitmap = bitmap.thumbnail(ICON_PIXELS, ICON_PIXELS);
    }
    Some(render_icon(bitmap.into_rgba8(), false))
}

fn png_thumbnail(source: impl BufRead + Seek) -> Option<RgbaImage> {
    let mut decoder = png::Decoder::new(source);
    decoder.set_limits(png::Limits {
        bytes: 2 * 1024 * 1024,
    });
    decoder.set_transformations(png::Transformations::ALPHA | png::Transformations::STRIP_16);
    let info = decoder.read_header_info().ok()?;
    let (width, height) = (info.width, info.height);
    let max_edge = width.max(height);
    if info.interlaced || max_edge > 2048 {
        return None;
    }

    // Sample one scanline at a time so even a large PNG never needs a
    // full-size pixel buffer.
    let mut reader = decoder.read_info().ok()?;
    let (color, _) = reader.output_color_type();
    let channels = color.samples();
    let divisor = max_edge.max(ICON_PIXELS);
    let thumb_width = (width * ICON_PIXELS / divisor).max(1);
    let thumb_height = (height * ICON_PIXELS / divisor).max(1);
    let mut thumbnail = RgbaImage::new(thumb_width, thumb_height);
    let mut y = 0;
    for thumb_y in 0..thumb_height {
        let wanted_y = (2 * thumb_y + 1) * height / (2 * thumb_height);
        while y < wanted_y {
            reader.next_row().ok()??;
            y += 1;
        }
        let row = reader.next_row().ok()??;
        y += 1;
        for thumb_x in 0..thumb_width {
            let x = (2 * thumb_x + 1) * width / (2 * thumb_width);
            let start = x as usize * channels;
            let rgba = match row.data().get(start..start + channels)? {
                &[gray, alpha] => [gray, gray, gray, alpha],
                &[r, g, b, a] => [r, g, b, a],
                _ => return None,
            };
            thumbnail.put_pixel(thumb_x, thumb_y, Rgba(rgba));
        }
    }
    Some(thumbnail)
}

fn svg_thumbnail(source: &[u8]) -> Option<Arc<RenderImage>> {
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(std::str::from_utf8(source).ok()?, &options).ok()?;
    let size = tree.size();
    let scale = ICON_PIXELS as f32 / size.width().max(size.height());
    let width = ((size.width() * scale).round() as u32).clamp(1, ICON_PIXELS);
    let height = ((size.height() * scale).round() as u32).clamp(1, ICON_PIXELS);
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Some(render_icon(
        RgbaImage::from_raw(width, height, pixmap.take())?,
        true,
    ))
}
