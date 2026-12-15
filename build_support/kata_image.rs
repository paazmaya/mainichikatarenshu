use std::{error::Error, io::Cursor, path::PathBuf};

/// Legacy configurations may contain names with no ASCII filename.
pub fn path(category: &str, romaji: &str) -> Option<PathBuf> {
    fn slug(value: &str) -> String {
        value
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join("-")
            .to_ascii_lowercase()
    }
    let category = slug(category);
    let name = slug(romaji);
    if category.is_empty() || name.is_empty() {
        return None;
    }
    Some(
        PathBuf::from("images")
            .join(category)
            .join(format!("{name}.png")),
    )
}

pub fn validate(bytes: &[u8]) -> Result<(), Box<dyn Error>> {
    let reader = png::Decoder::new(Cursor::new(bytes)).read_info()?;
    let info = reader.info();
    if (info.width, info.height) != (512, 512) {
        return Err("expected a 512 x 512 pixel PNG".into());
    }
    if info.color_type != png::ColorType::Indexed || info.animation_control.is_some() {
        return Err("expected a static indexed PNG".into());
    }
    let palette = info.palette.as_deref().ok_or("missing PNG palette")?;
    if palette.is_empty()
        || palette.len() > 12
        || !palette.chunks(3).all(
            |rgb| matches!(rgb, [r, g, b] if r == g && g == b && matches!(*r, 0 | 85 | 170 | 255)),
        )
    {
        return Err("use at most four palette entries: #000000, #555555, #AAAAAA, #FFFFFF".into());
    }
    if info
        .trns
        .as_deref()
        .is_some_and(|alpha| alpha.iter().any(|&a| a != 255))
    {
        return Err("use an opaque white background instead of transparency".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_preserve_variants_and_stay_inside_images() {
        assert_eq!(
            path("bo", "Shuji no Kon (Sho)").unwrap(),
            PathBuf::from("images/bo/shuji-no-kon-sho.png")
        );
        assert_eq!(
            path("../sai", "Tawata no Sai").unwrap(),
            PathBuf::from("images/sai/tawata-no-sai.png")
        );
        assert!(path("bo", "型").is_none());
    }

    #[test]
    fn enforces_indexed_dimensions_and_palette() {
        fn encode(width: u32, palette: Option<&[u8]>, transparent: bool) -> Vec<u8> {
            let mut bytes = Vec::new();
            let mut encoder = png::Encoder::new(&mut bytes, width, 512);
            if let Some(colors) = palette {
                encoder.set_color(png::ColorType::Indexed);
                encoder.set_palette(colors);
            }
            if transparent {
                encoder.set_trns(&[0][..]);
            }
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&vec![0; width as usize * 512])
                .unwrap();
            bytes
        }
        let palette = &[0, 0, 0, 85, 85, 85, 170, 170, 170, 255, 255, 255][..];
        validate(&encode(512, Some(palette), false)).unwrap();
        validate(&encode(512, Some(&[0, 0, 0, 255, 255, 255]), false)).unwrap();
        assert!(validate(&encode(511, Some(palette), false)).is_err());
        assert!(validate(&encode(512, None, false)).is_err());
        assert!(validate(&encode(512, Some(&[255, 0, 0]), false)).is_err());
        assert!(validate(&encode(512, Some(&[0; 15]), false)).is_err());
        assert!(validate(&encode(512, Some(palette), true)).is_err());
    }
}
