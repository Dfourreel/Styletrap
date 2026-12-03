use image::{
    codecs::png::PngEncoder, imageops::FilterType, DynamicImage, ExtendedColorType, ImageEncoder, ImageReader,
    Rgba, RgbaImage,
};
use std::{env, fs, path::PathBuf};

fn ink(src: &DynamicImage, max: u32) -> RgbaImage {
    let luma = src.resize(max, max, FilterType::Lanczos3).to_luma8();
    let mut out = RgbaImage::new(luma.width(), luma.height());
    for (x, y, p) in luma.enumerate_pixels() {
        let a = ((255.0 - p[0] as f32) * 1.15).clamp(0.0, 255.0) as u8;
        out.put_pixel(x, y, Rgba([255, 255, 255, a]));
    }
    out
}

fn cutout(src: &DynamicImage) -> RgbaImage {
    let luma = src.resize(1024, 1024, FilterType::Lanczos3).to_luma8();
    let (w, h) = luma.dimensions();
    let idx = |x: u32, y: u32| (y * w + x) as usize;
    let mut bg = vec![false; (w * h) as usize];
    let mut stack: Vec<(u32, u32)> = Vec::new();
    for x in 0..w {
        stack.push((x, 0));
        stack.push((x, h - 1));
    }
    for y in 0..h {
        stack.push((0, y));
        stack.push((w - 1, y));
    }
    while let Some((x, y)) = stack.pop() {
        let i = idx(x, y);
        if bg[i] || luma.get_pixel(x, y)[0] < 225 {
            continue;
        }
        bg[i] = true;
        if x > 0 { stack.push((x - 1, y)); }
        if y > 0 { stack.push((x, y - 1)); }
        if x + 1 < w { stack.push((x + 1, y)); }
        if y + 1 < h { stack.push((x, y + 1)); }
    }
    let near_bg = |x: u32, y: u32| {
        let (x0, y0) = (x.saturating_sub(2), y.saturating_sub(2));
        (y0..(y + 3).min(h)).any(|yy| (x0..(x + 3).min(w)).any(|xx| bg[idx(xx, yy)]))
    };
    let mut out = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            if bg[idx(x, y)] {
                continue;
            }
            let l = luma.get_pixel(x, y)[0];
            let px = if near_bg(x, y) {
                let a = ((255.0 - l as f32) / 195.0).clamp(0.0, 1.0);
                Rgba([8, 8, 8, (a * 255.0) as u8])
            } else {
                Rgba([l, l, l, 255])
            };
            out.put_pixel(x, y, px);
        }
    }
    out
}

fn icon(art: &RgbaImage, size: u32) -> RgbaImage {
    let fit = image::imageops::resize(
        art,
        ((size as f32) * 0.96 * art.width() as f32 / art.width().max(art.height()) as f32).max(1.0) as u32,
        ((size as f32) * 0.96 * art.height() as f32 / art.width().max(art.height()) as f32).max(1.0) as u32,
        FilterType::Lanczos3,
    );
    let mut out = RgbaImage::new(size, size);
    image::imageops::overlay(&mut out, &fit, ((size - fit.width()) / 2) as i64, ((size - fit.height()) / 2) as i64);
    out
}

fn write_ico(art: &RgbaImage) -> Vec<u8> {
    let sizes = [16u32, 24, 32, 48, 64, 128, 256];
    let blobs: Vec<Vec<u8>> = sizes
        .iter()
        .map(|&s| {
            let im = icon(art, s);
            if s == 256 {
                let mut png = Vec::new();
                PngEncoder::new(&mut png)
                    .write_image(im.as_raw(), s, s, ExtendedColorType::Rgba8)
                    .unwrap();
                return png;
            }
            let mask_row = ((s + 31) / 32 * 4) as usize;
            let mut b = Vec::new();
            for v in [40u32, s, s * 2] {
                b.extend(v.to_le_bytes());
            }
            b.extend(1u16.to_le_bytes());
            b.extend(32u16.to_le_bytes());
            for v in [0u32, s * s * 4 + mask_row as u32 * s, 0, 0, 0, 0] {
                b.extend(v.to_le_bytes());
            }
            for y in (0..s).rev() {
                for x in 0..s {
                    let p = im.get_pixel(x, y).0;
                    b.extend([p[2], p[1], p[0], p[3]]);
                }
            }
            b.extend(std::iter::repeat(0u8).take(mask_row * s as usize));
            b
        })
        .collect();

    let mut ico = Vec::new();
    ico.extend([0u16, 1, sizes.len() as u16].iter().flat_map(|v| v.to_le_bytes()));
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (s, blob) in sizes.iter().zip(&blobs) {
        let d = if *s >= 256 { 0 } else { *s as u8 };
        ico.extend([d, d, 0, 0]);
        ico.extend(1u16.to_le_bytes());
        ico.extend(32u16.to_le_bytes());
        ico.extend((blob.len() as u32).to_le_bytes());
        ico.extend(offset.to_le_bytes());
        offset += blob.len() as u32;
    }
    for blob in &blobs {
        ico.extend(blob);
    }
    ico
}

fn main() {
    println!("cargo:rerun-if-changed=assets/logo.webp");
    println!("cargo:rerun-if-changed=src/ui.html");
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());

    let ui = fs::read("src/ui.html").expect("src/ui.html");
    let packed = miniz_oxide::deflate::compress_to_vec(&ui, 9);
    fs::write(out.join("ui.deflate"), packed).expect("ui.deflate");
    let raw = ImageReader::open("assets/logo.webp")
        .expect("assets/logo.webp")
        .with_guessed_format()
        .unwrap()
        .decode()
        .expect("decode logo")
        .to_rgba8();
    let mut flat = RgbaImage::new(raw.width(), raw.height());
    for (x, y, p) in raw.enumerate_pixels() {
        let a = p[3] as f32 / 255.0;
        let c = |v: u8| (v as f32 * a + 255.0 * (1.0 - a)) as u8;
        flat.put_pixel(x, y, Rgba([c(p[0]), c(p[1]), c(p[2]), 255]));
    }
    let src = DynamicImage::ImageRgba8(flat);

    ink(&src, 640).save(out.join("logo.png")).expect("logo.png");
    let art = cutout(&src);
    image::imageops::resize(&art, 512, (512.0 * art.height() as f32 / art.width() as f32) as u32, FilterType::Lanczos3)
        .save(out.join("logo_art.png"))
        .expect("logo_art.png");
    fs::write(out.join("icon64.rgba"), icon(&art, 64).into_raw()).unwrap();

    let ico = out.join("styletrap.ico");
    fs::write(&ico, write_ico(&art)).unwrap();

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon(ico.to_str().unwrap());
        res.set("ProductName", "styletrap");
        res.set("FileDescription", "styletrap - Roblox Launcher");
        res.compile().expect("winresource");
    }
}
