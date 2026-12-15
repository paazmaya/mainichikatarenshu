use ab_glyph::{point, Font, FontRef, ScaleFont};
use image::{imageops::FilterType, GrayImage, Luma};
use std::{error::Error, path::Path};

pub fn illustration(bytes: &[u8]) -> image::ImageResult<GrayImage> {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)?
        .resize(90, 90, FilterType::Lanczos3)
        .to_luma_alpha8();
    Ok(GrayImage::from_fn(image.width(), image.height(), |x, y| {
        let [light, alpha] = image.get_pixel(x, y).0;
        Luma([((255 - light) as u16 * alpha as u16 / 255) as u8])
    }))
}

pub fn label(text: &str) -> Result<GrayImage, Box<dyn Error>> {
    let font = FontRef::try_from_slice(oxidocs_fonts_jp::OXI_GOTHIC)?;
    let scaled = font.as_scaled(96.0);
    let mut pen = 0.0;
    let mut outlines = Vec::new();
    for ch in text.chars() {
        let mut glyph = scaled.scaled_glyph(ch);
        if glyph.id.0 == 0 {
            return Err(format!("missing Japanese glyph: {ch}").into());
        }
        glyph.position = point(pen, 0.0);
        pen += scaled.h_advance(glyph.id);
        if let Some(outline) = scaled.outline_glyph(glyph) {
            outlines.push(outline);
        }
    }
    let mut bounds = outlines.first().ok_or("empty Japanese label")?.px_bounds();
    for glyph in &outlines {
        let rect = glyph.px_bounds();
        bounds.min.x = bounds.min.x.min(rect.min.x);
        bounds.min.y = bounds.min.y.min(rect.min.y);
        bounds.max.x = bounds.max.x.max(rect.max.x);
        bounds.max.y = bounds.max.y.max(rect.max.y);
    }
    let mut ink = GrayImage::new(bounds.width() as u32, bounds.height() as u32);
    for glyph in outlines {
        let offset = glyph.px_bounds().min - bounds.min;
        glyph.draw(|x, y, coverage| {
            ink.put_pixel(
                x + offset.x as u32,
                y + offset.y as u32,
                Luma([(coverage * 255.0) as u8]),
            );
        });
    }
    Ok(image::DynamicImage::ImageLuma8(ink)
        .resize(196, 64, FilterType::Lanczos3)
        .into_luma8())
}

/// ImageRaw uses MSB-first bits with each row padded to a byte boundary.
pub fn embed(out: &Path, file: &str, ink: GrayImage) -> std::io::Result<String> {
    let width = ink.width();
    let stride = width.div_ceil(8);
    let mut bits = vec![0u8; (stride * ink.height()) as usize];
    for (x, y, pixel) in ink.enumerate_pixels() {
        if pixel[0] >= 100 {
            bits[(y * stride + x / 8) as usize] |= 0x80 >> (x % 8);
        }
    }
    if bits.iter().all(|byte| *byte == 0) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("blank bitmap after monochrome conversion: {file}"),
        ));
    }
    std::fs::write(out.join(file), bits)?;
    Ok(format!(
        "ImageRaw::new(include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{file}\")), {width})"
    ))
}
