//! SVG import through rusty_svgtree (house branch): a document can't make Material read another file, and
//! the picture's size follows the SVG rules.

use materialcraft_formats::decode;
use materialcraft_image::Image;

fn alpha_sum(image: &Image) -> f32 {
    image.data.chunks_exact(4).map(|pixel| pixel[3]).sum()
}

/// An SVG naming a picture on this disk (by absolute path, `file://` URL and relative name) draws nothing
/// for it, while the rectangle beside it draws: resvg needed its string resolver turned off for this;
/// rusty_svgtree has no file access at all.
#[test]
fn an_svg_never_reads_a_file_it_names() {
    let dir = std::env::temp_dir().join(format!("fh-material-svg-href-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("solid.png");
    image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255])).save(&png).unwrap();
    let absolute = png.display().to_string();
    let url = format!("file:///{}", absolute.replace('\\', "/"));

    for href in [absolute.as_str(), url.as_str(), "solid.png"] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="8" height="8"><image width="8" height="8" xlink:href="{href}"/><image width="8" height="8" href="{href}"/></svg>"#
        );
        let image = decode(svg.as_bytes(), true).unwrap();
        assert_eq!((image.w, image.h), (8, 8));
        assert_eq!(alpha_sum(&image), 0.0, "{href} was drawn");

        let with_rect = svg.replace("</svg>", r#"<rect width="4" height="8" fill="blue"/></svg>"#);
        let image = decode(with_rect.as_bytes(), true).unwrap();
        assert_eq!(alpha_sum(&image), 32.0, "the rectangle beside {href} was not drawn");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A width without a height takes the height from the viewBox's aspect, as browsers do (resvg 0.47 gave
/// the viewBox's own height and drew the picture letterboxed in it).
#[test]
fn an_svg_with_only_a_width_keeps_its_aspect() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="200" viewBox="0 0 50 100"><rect width="50" height="100" fill="red"/></svg>"#;
    let image = decode(svg, true).unwrap();
    assert_eq!((image.w, image.h), (200, 400));
    assert_eq!(alpha_sum(&image), 200.0 * 400.0);
}
