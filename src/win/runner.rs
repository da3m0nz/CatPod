//! The animated tray runners: the built-in cat, parrot and horse, plus any
//! runner the user drops into %LOCALAPPDATA%\YoRHa Software\CatPod\Runners.

use super::util::data_folder;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, DestroyIcon, HICON, ICONINFO};

macro_rules! frames {
    ($runner:literal, $($i:literal),*) => {
        &[$(include_bytes!(concat!("../../assets/runners/", $runner, "/", $runner, "_", $i, ".png"))),*]
    };
}

pub const BUILT_IN: [(&str, &[&[u8]]); 3] = [
    ("cat", frames!("cat", 0, 1, 2, 3, 4)),
    ("parrot", frames!("parrot", 0, 1, 2, 3, 4, 5, 6, 7, 8, 9)),
    ("horse", frames!("horse", 0, 1, 2, 3, 4)),
];

/// RGBA, straight alpha.
#[derive(Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub fn decode_png(bytes: &[u8]) -> Option<Image> {
    let mut decoder = png::Decoder::new(bytes);
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).ok()?;
    buffer.truncate(info.buffer_size());
    let pixels = match info.color_type {
        png::ColorType::Rgba => buffer,
        png::ColorType::GrayscaleAlpha => buffer.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        _ => return None,
    };
    Some(Image { width: info.width, height: info.height, pixels })
}

/// Area-averaging resize in premultiplied space, so thin strokes stay smooth.
pub fn resize(image: &Image, size: u32) -> Image {
    if image.width == size && image.height == size {
        return image.clone();
    }
    let mut pixels = vec![0u8; (size * size * 4) as usize];
    let sx = image.width as f32 / size as f32;
    let sy = image.height as f32 / size as f32;
    for y in 0..size {
        for x in 0..size {
            let (x0, x1) = (x as f32 * sx, (x + 1) as f32 * sx);
            let (y0, y1) = (y as f32 * sy, (y + 1) as f32 * sy);
            let mut sum = [0f32; 4];
            let mut weight = 0f32;
            let mut yy = y0.floor() as u32;
            while (yy as f32) < y1 && yy < image.height {
                let wy = (y1.min(yy as f32 + 1.0) - y0.max(yy as f32)).max(0.0);
                let mut xx = x0.floor() as u32;
                while (xx as f32) < x1 && xx < image.width {
                    let wx = (x1.min(xx as f32 + 1.0) - x0.max(xx as f32)).max(0.0);
                    let w = wx * wy;
                    let i = ((yy * image.width + xx) * 4) as usize;
                    let a = image.pixels[i + 3] as f32 / 255.0;
                    for c in 0..3 {
                        sum[c] += image.pixels[i + c] as f32 * a * w;
                    }
                    sum[3] += a * w;
                    weight += w;
                    xx += 1;
                }
                yy += 1;
            }
            let o = ((y * size + x) * 4) as usize;
            if weight > 0.0 && sum[3] > 0.0 {
                for c in 0..3 {
                    pixels[o + c] = (sum[c] / sum[3]).round().clamp(0.0, 255.0) as u8;
                }
                pixels[o + 3] = (sum[3] / weight * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Image { width: size, height: size, pixels }
}

/// Paints every visible pixel in one colour, keeping the shape (alpha).
pub fn tint(image: &Image, rgb: [u8; 3]) -> Image {
    let mut out = image.clone();
    for p in out.pixels.chunks_exact_mut(4) {
        p[0] = rgb[0];
        p[1] = rgb[1];
        p[2] = rgb[2];
    }
    out
}

pub fn create_icon(image: &Image) -> Option<HICON> {
    unsafe {
        let header = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: image.width as i32,
            biHeight: -(image.height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let target = std::slice::from_raw_parts_mut(bits as *mut u8, image.pixels.len());
        for (dst, src) in target.chunks_exact_mut(4).zip(image.pixels.chunks_exact(4)) {
            dst.copy_from_slice(&[src[2], src[1], src[0], src[3]]);
        }
        let mask = CreateBitmap(image.width as i32, image.height as i32, 1, 1, None);
        let icon_info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&icon_info).ok();
        let _ = DeleteObject(color);
        let _ = DeleteObject(mask);
        icon
    }
}

pub struct RunnerInfo {
    pub key: String,
    pub custom: bool,
}

pub fn custom_folder() -> std::path::PathBuf {
    let folder = data_folder().join("Runners");
    let _ = std::fs::create_dir_all(&folder);
    folder
}

/// Built-in runners first, then folders under the Runners folder that hold PNG frames.
pub fn list() -> Vec<RunnerInfo> {
    let mut runners: Vec<RunnerInfo> = BUILT_IN.iter().map(|(key, _)| RunnerInfo { key: (*key).to_owned(), custom: false }).collect();
    if let Ok(entries) = std::fs::read_dir(custom_folder()) {
        let mut custom: Vec<String> = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter(|e| !custom_frame_paths(&e.path()).is_empty())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        custom.sort_by_key(|name| name.to_lowercase());
        runners.extend(custom.into_iter().map(|key| RunnerInfo { key, custom: true }));
    }
    runners
}

fn custom_frame_paths(folder: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(folder)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")))
                .collect()
        })
        .unwrap_or_default();
    paths.sort_by(|a, b| natural_key(a).cmp(&natural_key(b)));
    paths.truncate(60);
    paths
}

fn natural_key(path: &std::path::Path) -> (String, u64) {
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    let digits: String = stem.chars().rev().take_while(|c| c.is_ascii_digit()).collect::<Vec<_>>().into_iter().rev().collect();
    let prefix = stem[..stem.len() - digits.len()].to_owned();
    (prefix, digits.parse().unwrap_or(0))
}

pub fn load_frames(key: &str) -> Vec<Image> {
    if let Some((_, frames)) = BUILT_IN.iter().find(|(k, _)| *k == key) {
        return frames.iter().filter_map(|bytes| decode_png(bytes)).collect();
    }
    custom_frame_paths(&custom_folder().join(key))
        .iter()
        .filter_map(|path| std::fs::read(path).ok())
        .filter_map(|bytes| decode_png(&bytes))
        .filter(|image| image.width <= 256 && image.height <= 256)
        .collect()
}

pub struct IconSet {
    pub icons: Vec<HICON>,
}

impl IconSet {
    /// Tray frames: built-in art is black, so it is tinted light on a dark taskbar.
    /// Custom art keeps its own colours.
    pub fn build(key: &str, size: u32, dark_taskbar: bool) -> IconSet {
        let mut frames = load_frames(key);
        if frames.is_empty() {
            frames = load_frames("cat");
        }
        let custom = !BUILT_IN.iter().any(|(k, _)| *k == key);
        let icons = frames
            .iter()
            .map(|frame| {
                let resized = resize(frame, size);
                if custom {
                    resized
                } else if dark_taskbar {
                    tint(&resized, [0xF2, 0xF1, 0xEC])
                } else {
                    tint(&resized, [0x1F, 0x1E, 0x1C])
                }
            })
            .filter_map(|image| create_icon(&image))
            .collect();
        IconSet { icons }
    }
}

impl Drop for IconSet {
    fn drop(&mut self) {
        for icon in self.icons.drain(..) {
            unsafe {
                let _ = DestroyIcon(icon);
            }
        }
    }
}
