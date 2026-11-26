use crate::{FormatError, Result};
use materialcraft_image::{Image, Kind, MAX_SIDE, srgb_to_linear};
// Remade With Rust: rusty_svgtree parses (through rusty_xml) and draws (with rusty_raster) in place
// of resvg/usvg/tiny-skia. It is built without its `raster-images` and `fonts` features, as resvg
// was built without them here: embedded raster pictures and text draw nothing. It has no file or
// network access, so a document's links to other files are never followed (resvg needed its
// string resolver turned off for that).
use rusty_svgtree::rusty_raster::{Pixmap, Transform};

pub(crate) fn decode(bytes: &[u8]) -> Result<Image> {
    if bytes.len() > 16 << 20 {
        return Err(FormatError::Image("SVG exceeds the 16 MiB limit".into()));
    }

    let options = rusty_svgtree::Options::default();
    let tree = rusty_svgtree::Tree::from_data(bytes, &options).map_err(|error| FormatError::Image(error.to_string()))?;
    let size = tree.size().to_int_size();
    let (width, height) = (size.width(), size.height());
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(FormatError::Image(format!("SVG exceeds {MAX_SIDE} pixels")));
    }

    let mut pixels = Pixmap::new(width, height).ok_or_else(|| FormatError::Image("could not allocate SVG image".into()))?;
    rusty_svgtree::render(&tree, Transform::identity(), &mut pixels.as_mut());
    Ok(Image::generate(width, height, Kind::Color, |x, y| {
        let pixel = pixels.pixel(x, y).map(|pixel| pixel.demultiply());
        pixel.map_or([0.0; 4], |pixel| {
            [
                srgb_to_linear(f32::from(pixel.red()) / 255.0),
                srgb_to_linear(f32::from(pixel.green()) / 255.0),
                srgb_to_linear(f32::from(pixel.blue()) / 255.0),
                f32::from(pixel.alpha()) / 255.0,
            ]
        })
    }))
}
