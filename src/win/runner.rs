//! The animated tray runners: the built-in ones, plus any
//! runner the user drops into %LOCALAPPDATA%\YoRHa Software\CatPod\Runners.

use super::util::data_folder;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, DestroyIcon, HICON, ICONINFO};

macro_rules! frames {
    ($runner:literal, $($i:literal),*) => {
        &[$(include_bytes!(concat!("../../assets/runners/", $runner, "/", $runner, "_", $i, ".png"))),*]
    };
}

/// A runner that ships with the app. `color` runners keep their own colours;
/// the others are tinted to suit the taskbar.
pub struct Runner {
    pub key: &'static str,
    pub name: &'static str,
    pub name_fa: &'static str,
    pub color: bool,
    pub frames: &'static [&'static [u8]],
}

/// The cat, parrot and horse from RunCat 365, then runners from the RunCat
/// Runner Gallery (see assets/runners/CREDITS.md).
pub const BUILT_IN: [Runner; 33] = [
    Runner { key: "cat", name: "Cat", name_fa: "گربه", color: false, frames: frames!("cat", 0, 1, 2, 3, 4) },
    Runner { key: "parrot", name: "Parrot", name_fa: "طوطی", color: false, frames: frames!("parrot", 0, 1, 2, 3, 4, 5, 6, 7, 8, 9) },
    Runner { key: "horse", name: "Horse", name_fa: "اسب", color: false, frames: frames!("horse", 0, 1, 2, 3, 4) },
    Runner { key: "bird", name: "Bird", name_fa: "پرنده", color: false, frames: frames!("bird", 0, 1, 2, 3, 4) },
    Runner { key: "swift-bird", name: "Swift", name_fa: "پرستو", color: false, frames: frames!("swift-bird", 0, 1, 2, 3, 4, 5, 6, 7) },
    Runner { key: "chicken", name: "Chicken", name_fa: "مرغ", color: false, frames: frames!("chicken", 0, 1, 2, 3, 4) },
    Runner { key: "rabbit", name: "Rabbit", name_fa: "خرگوش", color: false, frames: frames!("rabbit", 0, 1, 2, 3, 4) },
    Runner { key: "frog", name: "Frog", name_fa: "قورباغه", color: false, frames: frames!("frog", 0, 1, 2, 3, 4) },
    Runner { key: "fox", name: "Fox", name_fa: "روباه", color: false, frames: frames!("fox", 0, 1, 2, 3, 4, 5, 6, 7) },
    Runner { key: "deer", name: "Deer", name_fa: "گوزن", color: false, frames: frames!("deer", 0, 1, 2, 3, 4, 5, 6, 7, 8) },
    Runner { key: "dinosaur", name: "Dinosaur", name_fa: "دایناسور", color: false, frames: frames!("dinosaur", 0, 1, 2, 3, 4, 5, 6) },
    Runner { key: "wave-octopus", name: "Octopus", name_fa: "هشت‌پا", color: true, frames: frames!("wave-octopus", 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11) },
    Runner { key: "toy-poodle", name: "Toy Poodle", name_fa: "پودل", color: false, frames: frames!("toy-poodle", 0, 1, 2, 3, 4, 5, 6, 7) },
    Runner { key: "chihuahua", name: "Chihuahua", name_fa: "چیواوا", color: false, frames: frames!("chihuahua", 0, 1, 2, 3, 4, 5) },
    Runner { key: "shiba-inu", name: "Shiba Inu", name_fa: "شیبا اینو", color: false, frames: frames!("shiba-inu", 0, 1, 2, 3, 4, 5, 6, 7) },
    Runner { key: "beagle", name: "Beagle", name_fa: "بیگل", color: false, frames: frames!("beagle", 0, 1, 2, 3, 4, 5, 6, 7, 8) },
    Runner { key: "welsh-corgi", name: "Corgi", name_fa: "کورگی", color: false, frames: frames!("welsh-corgi", 0, 1, 2, 3, 4, 5, 6) },
    Runner { key: "jack-russell-terrier", name: "Jack Russell", name_fa: "جک راسل", color: false, frames: frames!("jack-russell-terrier", 0, 1, 2, 3, 4, 5, 6) },
    Runner { key: "golden-retriever", name: "Retriever", name_fa: "رتریور", color: false, frames: frames!("golden-retriever", 0, 1, 2, 3, 4, 5, 6, 7) },
    Runner { key: "stick-figure", name: "Stick Figure", name_fa: "آدمک", color: false, frames: frames!("stick-figure", 0, 1, 2, 3, 4) },
    Runner { key: "dribbling", name: "Dribbling", name_fa: "دریبل", color: false, frames: frames!("dribbling", 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15) },
    Runner { key: "metal-guitarist", name: "Guitarist", name_fa: "گیتاریست", color: false, frames: frames!("metal-guitarist", 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11) },
    Runner { key: "rubber-duck", name: "Rubber Duck", name_fa: "اردک", color: false, frames: frames!("rubber-duck", 0, 1, 2, 3, 4, 5) },
    Runner { key: "cow-abduction", name: "UFO", name_fa: "بشقاب‌پرنده", color: false, frames: frames!("cow-abduction", 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13) },
    Runner { key: "record-player", name: "Turntable", name_fa: "گرامافون", color: false, frames: frames!("record-player", 0, 1, 2, 3, 4) },
    Runner { key: "wankel-engine", name: "Wankel", name_fa: "موتور وانکل", color: false, frames: frames!("wankel-engine", 0, 1, 2, 3, 4, 5, 6, 7, 8, 9) },
    Runner { key: "icosahedron", name: "Icosahedron", name_fa: "بیست‌وجهی", color: false, frames: frames!("icosahedron", 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11) },
    Runner { key: "pinwheel", name: "Pinwheel", name_fa: "فرفره", color: true, frames: frames!("pinwheel", 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15) },
    Runner { key: "spinning-bonfire", name: "Bonfire", name_fa: "آتش", color: true, frames: frames!("spinning-bonfire", 0, 1, 2, 3, 4, 5, 6, 7, 8, 9) },
    Runner { key: "christmas-tree", name: "Pine Tree", name_fa: "درخت کاج", color: true, frames: frames!("christmas-tree", 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11) },
    Runner { key: "blinky-eyes", name: "Blinky Eyes", name_fa: "چشم‌ها", color: true, frames: frames!("blinky-eyes", 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11) },
    Runner { key: "dojo-panda", name: "Dojo Panda", name_fa: "پاندا", color: true, frames: frames!("dojo-panda", 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11) },
    Runner { key: "uhooi", name: "Uhooi", name_fa: "اوهویی", color: true, frames: frames!("uhooi", 0, 1, 2, 3, 4, 5, 6, 7, 8, 9) },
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
    let mut runners: Vec<RunnerInfo> = BUILT_IN.iter().map(|r| RunnerInfo { key: r.key.to_owned(), custom: false }).collect();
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
    if let Some(runner) = built_in(key) {
        return runner.frames.iter().filter_map(|bytes| decode_png(bytes)).collect();
    }
    custom_frame_paths(&custom_folder().join(key))
        .iter()
        .filter_map(|path| std::fs::read(path).ok())
        .filter_map(|bytes| decode_png(&bytes))
        .filter(|image| image.width <= 256 && image.height <= 256)
        .collect()
}

pub fn built_in(key: &str) -> Option<&'static Runner> {
    BUILT_IN.iter().find(|r| r.key == key)
}

/// A runner's frames, ready to show: square, and whether they keep their colours.
pub struct Art {
    pub frames: Vec<Image>,
    pub color: bool,
}

impl Art {
    /// Falls back to the cat when a runner has no frames.
    pub fn load(key: &str) -> Art {
        let (key, mut frames) = (key, load_frames(key));
        let key = if frames.is_empty() {
            frames = load_frames("cat");
            "cat"
        } else {
            key
        };
        let color = built_in(key).map_or_else(|| is_color(&frames), |r| r.color);
        Art { frames: square(&frames), color }
    }

    /// Every frame at `size` pixels, tinted with `rgb` unless the runner has its own colours.
    pub fn at(&self, size: u32, rgb: [u8; 3]) -> Vec<Image> {
        self.frames.iter().map(|f| self.paint(&resize(f, size), rgb)).collect()
    }

    /// Every frame at its own size, tinted with `rgb` unless the runner has its own colours.
    pub fn tinted(&self, rgb: [u8; 3]) -> Vec<Image> {
        self.frames.iter().map(|f| self.paint(f, rgb)).collect()
    }

    fn paint(&self, image: &Image, rgb: [u8; 3]) -> Image {
        if self.color {
            image.clone()
        } else {
            tint(image, rgb)
        }
    }
}

/// True when the art uses colour, not only greys: such runners are never tinted.
pub fn is_color(frames: &[Image]) -> bool {
    frames.iter().any(|f| {
        f.pixels.chunks_exact(4).any(|p| p[3] > 96 && p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2]) > 40)
    })
}

/// The tray icon is square. Square frames are kept as drawn; wider or taller
/// ones are cropped to what any frame covers and centred in a square, so they
/// keep their shape instead of being squeezed.
pub fn square(frames: &[Image]) -> Vec<Image> {
    let Some(first) = frames.first() else { return Vec::new() };
    if first.width == first.height {
        return frames.to_vec();
    }
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for f in frames {
        for y in 0..f.height {
            for x in 0..f.width {
                if f.pixels[((y * f.width + x) * 4 + 3) as usize] > 0 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x + 1);
                    y1 = y1.max(y + 1);
                }
            }
        }
    }
    if x0 >= x1 || y0 >= y1 {
        return frames.to_vec();
    }
    let (w, h) = (x1 - x0, y1 - y0);
    let side = w.max(h);
    let (dx, dy) = ((side - w) / 2, (side - h) / 2);
    frames
        .iter()
        .map(|f| {
            let mut pixels = vec![0u8; (side * side * 4) as usize];
            for y in 0..h.min(f.height.saturating_sub(y0)) {
                for x in 0..w.min(f.width.saturating_sub(x0)) {
                    let from = (((y + y0) * f.width + x + x0) * 4) as usize;
                    let to = (((y + dy) * side + x + dx) * 4) as usize;
                    pixels[to..to + 4].copy_from_slice(&f.pixels[from..from + 4]);
                }
            }
            Image { width: side, height: side, pixels }
        })
        .collect()
}

pub struct IconSet {
    pub icons: Vec<HICON>,
}

impl IconSet {
    /// Tray frames, tinted light on a dark taskbar and dark on a light one.
    pub fn build(key: &str, size: u32, dark_taskbar: bool) -> IconSet {
        let rgb = if dark_taskbar { [0xF2, 0xF1, 0xEC] } else { [0x1F, 0x1E, 0x1C] };
        let icons = Art::load(key).at(size, rgb).iter().filter_map(create_icon).collect();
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
