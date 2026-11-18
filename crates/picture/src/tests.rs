#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use image::{GenericImageView, ImageDecoder, ImageEncoder, RgbaImage};

fn rgba(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| Rgba([(x * 13) as u8, (y * 29) as u8, (x * y) as u8, (255 - x) as u8]))
}

fn every_png_colour_type() -> Vec<DynamicImage> {
    let base = DynamicImage::ImageRgba8(rgba(37, 21));
    vec![
        DynamicImage::ImageLuma8(base.to_luma8()),
        DynamicImage::ImageLumaA8(base.to_luma_alpha8()),
        DynamicImage::ImageRgb8(base.to_rgb8()),
        base.clone(),
        DynamicImage::ImageLuma16(base.to_luma16()),
        DynamicImage::ImageLumaA16(base.to_luma_alpha16()),
        DynamicImage::ImageRgb16(base.to_rgb16()),
        DynamicImage::ImageRgba16(base.to_rgba16()),
    ]
}

fn image_write(img: &DynamicImage, f: ImageFormat) -> Vec<u8> {
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), f).unwrap();
    out
}

#[test]
fn png_round_trips_every_colour_type() {
    for img in every_png_colour_type() {
        let png = img.to_png().unwrap();
        assert_eq!(dimensions(&png).unwrap(), (37, 21));
        assert_eq!(load(&png).unwrap(), img, "{:?}", img.color());
        assert_eq!(encode(&img, ImageFormat::Png).unwrap(), png);
    }
}

/// The PNG decoder gives what `image`'s own decoder (png 0.18) gave, and `image` reads ours back
/// unchanged.
#[test]
fn png_decodes_like_image() {
    for img in every_png_colour_type() {
        let theirs = image_write(&img, ImageFormat::Png);
        assert_eq!(load(&theirs).unwrap(), image::load_from_memory(&theirs).unwrap());
        assert_eq!(dimensions(&theirs).unwrap(), image::ImageReader::new(Cursor::new(&theirs)).with_guessed_format().unwrap().into_dimensions().unwrap());
        assert_eq!(image::load_from_memory(&img.to_png().unwrap()).unwrap(), img);
    }
}

#[test]
fn png_icc_profile_is_written() {
    let icc = vec![7u8; 300];
    let png = png_bytes_with_icc(4, 3, ExtendedColorType::Rgb8, &[9; 36], Some(&icc)).unwrap();
    let mut dec = image::codecs::png::PngDecoder::new(Cursor::new(&png)).unwrap();
    assert_eq!(dec.icc_profile().unwrap(), Some(icc));
}

#[test]
fn png_limits_are_honoured() {
    let png = rgba(40, 30).to_png().unwrap();
    let mut limits = Limits::default();
    limits.max_image_width = Some(39);
    assert!(matches!(decode(&png, &limits), Err(ImageError::Limits(_))));
    let mut limits = Limits::default();
    limits.max_alloc = Some(40 * 30 * 4 - 1);
    assert!(matches!(decode(&png, &limits), Err(ImageError::Limits(_))));
    assert!(decode(&png, &Limits::default()).is_ok());
}

#[test]
fn garbage_and_cut_files_are_errors() {
    assert!(load(b"not a picture").is_err());
    assert!(dimensions(b"not a picture").is_err());
    let png = rgba(16, 16).to_png().unwrap();
    assert!(load(&png[..png.len() / 2]).is_err());
}

#[test]
fn webp_decodes_like_image_and_round_trips() {
    for img in [DynamicImage::ImageRgba8(rgba(19, 7)), DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rgba(19, 7)).to_rgb8())] {
        let theirs = image_write(&img, ImageFormat::WebP);
        assert_eq!(load(&theirs).unwrap(), image::load_from_memory(&theirs).unwrap());
        let ours = encode(&img, ImageFormat::WebP).unwrap();
        assert_eq!(load(&ours).unwrap(), img);
        assert_eq!(image::load_from_memory(&ours).unwrap(), img);
        assert_eq!(dimensions(&ours).unwrap(), (19, 7));
    }
    let icc = vec![3u8; 200];
    let webp = webp_bytes(2, 2, ExtendedColorType::Rgb8, &[1; 12], Some(&icc)).unwrap();
    let mut dec = image::codecs::webp::WebPDecoder::new(Cursor::new(&webp)).unwrap();
    assert_eq!(dec.icc_profile().unwrap(), Some(icc));
}

#[test]
fn gif_decodes_like_image() {
    let img = DynamicImage::ImageRgba8(rgba(23, 11));
    let theirs = image_write(&img, ImageFormat::Gif);
    assert_eq!(load(&theirs).unwrap(), image::load_from_memory(&theirs).unwrap());
    assert_eq!(dimensions(&theirs).unwrap(), (23, 11));
}

fn max_diff(a: &[u8], b: &[u8]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0)
}

#[test]
fn jpeg_decodes_within_a_few_levels_of_image() {
    let img = DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rgba(64, 48)).to_rgb8());
    let jpg = image_write(&img, ImageFormat::Jpeg);
    let ours = load(&jpg).unwrap();
    let theirs = image::load_from_memory(&jpg).unwrap();
    assert_eq!(ours.color(), theirs.color());
    assert_eq!(ours.dimensions(), theirs.dimensions());
    assert!(max_diff(ours.as_bytes(), theirs.as_bytes()) <= 5);
    let grey = DynamicImage::ImageLuma8(img.to_luma8());
    let g = image_write(&grey, ImageFormat::Jpeg);
    assert_eq!(load(&g).unwrap().color(), ColorType::L8);
}

#[test]
fn jpeg_writes_icc_and_reads_back() {
    let icc = vec![5u8; 1000];
    let img = DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rgba(32, 32)).to_rgb8());
    let jpg = jpeg_bytes(32, 32, ExtendedColorType::Rgb8, img.as_bytes(), 95, Some(&icc)).unwrap();
    let mut dec = image::codecs::jpeg::JpegDecoder::new(Cursor::new(&jpg)).unwrap();
    assert_eq!(dec.icc_profile().unwrap(), Some(icc));
    // As close to the source as image's own encoder at the same quality (what upstream wrote). The
    // pattern's sharp wraps (x * 13, y * 29) cost both encoders more than a photo would.
    let back = image::load_from_memory(&jpg).unwrap();
    let mut theirs = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut theirs, 95).write_image(img.as_bytes(), 32, 32, ExtendedColorType::Rgb8).unwrap();
    let theirs = image::load_from_memory(&theirs).unwrap();
    let mean = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(x, y)| f64::from(x.abs_diff(*y))).sum::<f64>() / a.len() as f64;
    let (ours_max, image_max) = (max_diff(back.as_bytes(), img.as_bytes()), max_diff(theirs.as_bytes(), img.as_bytes()));
    let (ours_mean, image_mean) = (mean(back.as_bytes(), img.as_bytes()), mean(theirs.as_bytes(), img.as_bytes()));
    assert!(ours_mean <= image_mean * 1.25 + 0.25, "mean error {ours_mean:.3} against image's {image_mean:.3}");
    assert!(ours_max <= image_max + 8, "max error {ours_max} against image's {image_max}");
    assert!(jpeg_bytes(2, 2, ExtendedColorType::Rgba8, &[0; 16], 95, None).is_err());
}

/// A JPEG cut short goes to `image`'s zune-jpeg and reads exactly as `image` reads it (the earlier
/// glue retried it in rusty_jpeg with an end-of-image marker added, which gave other pixels).
#[test]
fn a_cut_short_jpeg_reads_as_image_reads_it() {
    let img = DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rgba(64, 48)).to_rgb8());
    let jpg = image_write(&img, ImageFormat::Jpeg);
    assert_eq!(jpeg_reads_with_rusty_jpeg(&jpg), Some(true));
    let cut = &jpg[..jpg.len() * 2 / 3];
    assert_eq!(jpeg_reads_with_rusty_jpeg(cut), Some(false));
    let theirs = image::load_from_memory(cut).unwrap();
    assert_eq!(load(cut).unwrap(), theirs);
    assert_eq!(jpeg_reads_with_rusty_jpeg(b"not a jpeg"), None);
}

/// A four-ink JPEG reads alike through rusty_jpeg and through the fallback (`image` asks zune-jpeg
/// for RGB, which converts CMYK correctly; zune's RGBA path garbles it, storytold/anicraft#447),
/// and both give the inks' colours, cut short too.
#[test]
fn a_cmyk_jpeg_reads_alike_through_both_decoders() {
    let (w, h) = (16u16, 16u16);
    let mut cmyk = Vec::new();
    for y in 0..h {
        for x in 0..w {
            cmyk.extend_from_slice(match (x < 8, y < 8) {
                (true, true) => &[255, 0, 0, 0],
                (false, true) => &[0, 255, 0, 0],
                (true, false) => &[0, 0, 255, 0],
                (false, false) => &[0, 0, 0, 128],
            });
        }
    }
    let mut jpg = Vec::new();
    rusty_jpeg::encode::Encoder::new(&mut jpg, 95).encode(&cmyk, w, h, rusty_jpeg::encode::ColorType::Cmyk).unwrap();
    assert_eq!(jpeg_reads_with_rusty_jpeg(&jpg), Some(true));
    let ours = load(&jpg).unwrap();
    let fallback = zune_jpeg(&jpg, &Limits::default()).unwrap();
    assert_eq!((ours.color(), fallback.color()), (ColorType::Rgb8, ColorType::Rgb8));
    assert!(max_diff(ours.as_bytes(), fallback.as_bytes()) <= 8, "the two decoders agree on CMYK");
    let near = |img: &DynamicImage, x: u32, y: u32, want: [u8; 3]| {
        let p = img.to_rgb8().get_pixel(x, y).0;
        assert!(p.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 16), "({x},{y}) {p:?} not near {want:?}");
    };
    for img in [&ours, &fallback] {
        near(img, 3, 3, [0, 255, 255]);
        near(img, 12, 3, [255, 0, 255]);
        near(img, 3, 12, [255, 255, 0]);
        near(img, 12, 12, [127, 127, 127]);
    }
    // Cut short (the top rows kept), at a size zune-jpeg still reads: rusty_jpeg refuses it, the
    // fallback reads it as image reads it, and the top quarters are still the inks' colours.
    let (w, h) = (64u16, 64u16);
    let mut cmyk = Vec::new();
    for _ in 0..h {
        for x in 0..w {
            cmyk.extend_from_slice(if x < 32 { &[255, 0, 0, 0] } else { &[0, 255, 0, 0] });
        }
    }
    let mut big = Vec::new();
    rusty_jpeg::encode::Encoder::new(&mut big, 95).encode(&cmyk, w, h, rusty_jpeg::encode::ColorType::Cmyk).unwrap();
    // Halfway through the scan (a flat picture's headers outweigh its entropy-coded data).
    let sos = big.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
    let cut = &big[..sos + (big.len() - sos) / 2];
    assert_eq!(jpeg_reads_with_rusty_jpeg(cut), Some(false));
    let img = load(cut).unwrap();
    assert_eq!(img, image::load_from_memory(cut).unwrap());
    near(&img, 8, 4, [0, 255, 255]);
    near(&img, 56, 4, [255, 0, 255]);
}

/// `decode_checked` shows the caller the header's size before decoding, gives what `decode` gives
/// when it accepts, and decodes nothing when it refuses.
#[test]
fn decode_checked_reads_the_header_once_and_asks_first() {
    let img = DynamicImage::ImageRgba8(rgba(40, 30));
    let rgb = DynamicImage::ImageRgb8(img.to_rgb8());
    let tga = image_write(&img, ImageFormat::Tga);
    for (data, f) in [
        (img.to_png().unwrap(), ImageFormat::Png),
        (encode(&img, ImageFormat::WebP).unwrap(), ImageFormat::WebP),
        (image_write(&rgb, ImageFormat::Jpeg), ImageFormat::Jpeg),
        (image_write(&img, ImageFormat::Gif), ImageFormat::Gif),
        (tga, ImageFormat::Tga),
    ] {
        let mut seen = None;
        let got = decode_checked(&data, f, &Limits::default(), |w, h| {
            seen = Some((w, h));
            Ok::<(), ()>(())
        })
        .unwrap();
        assert_eq!(seen, Some((40, 30)), "{f:?}");
        assert_eq!(got, decode_as(&data, f, &Limits::default()).unwrap(), "{f:?}");
        assert!(matches!(decode_checked(&data, f, &Limits::default(), |_, _| Err("too big")), Err(Refusal::Check("too big"))), "{f:?}");
    }
    assert!(matches!(decode_checked(b"not a png", ImageFormat::Png, &Limits::default(), |_, _| Ok::<(), ()>(())), Err(Refusal::Header(_))));
}

/// The swap check on real files: every file in `MATERIALCRAFT_PICTURE_CORPUS` (a folder) decodes
/// here as `image` 0.25's own decoders decoded it: PNG and WebP identical, JPEG within a stated
/// tolerance. Prints one line per file. Run with `--ignored --nocapture`.
#[test]
#[ignore = "needs MATERIALCRAFT_PICTURE_CORPUS"]
fn corpus_decodes_like_image() {
    let dir = std::env::var("MATERIALCRAFT_PICTURE_CORPUS").expect("MATERIALCRAFT_PICTURE_CORPUS");
    let mut paths: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_file()).collect();
    paths.sort();
    let (mut same, mut near, mut both_fail, mut worse) = (0, 0, 0, Vec::new());
    for path in paths {
        let data = std::fs::read(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let theirs = image::load_from_memory(&data);
        let ours = load(&data);
        match (&ours, &theirs) {
            (Ok(a), Ok(b)) if a == b => {
                same += 1;
                println!("same  {name} {:?} {}x{}", a.color(), a.width(), a.height());
            }
            (Ok(a), Ok(b)) if a.color() == b.color() && a.dimensions() == b.dimensions() => {
                let d = max_diff(a.as_bytes(), b.as_bytes());
                let over = a.as_bytes().iter().zip(b.as_bytes()).filter(|(x, y)| x.abs_diff(**y) > 3).count();
                println!("near  {name} {:?} max {d}, {over} samples over 3 of {}", a.color(), a.as_bytes().len());
                if format(&data) == Some(ImageFormat::Jpeg) && d <= 12 {
                    near += 1;
                } else {
                    worse.push(name);
                }
            }
            (Err(a), Err(b)) => {
                both_fail += 1;
                println!("fail  {name} both: ours {a} / image {b}");
            }
            (a, b) => {
                println!(
                    "DIFF  {name} ours {:?} / image {:?}",
                    a.as_ref().map(|i| (i.color(), i.dimensions())),
                    b.as_ref().map(|i| (i.color(), i.dimensions()))
                );
                worse.push(name);
            }
        }
    }
    println!("identical {same}, JPEG within 12 levels {near}, refused by both {both_fail}, different {}", worse.len());
    assert!(worse.is_empty(), "{worse:?}");
}
