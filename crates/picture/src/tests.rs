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
        (image_write(&img, ImageFormat::Bmp), ImageFormat::Bmp),
        (image_write(&img, ImageFormat::Tiff), ImageFormat::Tiff),
        (image_write(&DynamicImage::ImageRgb32F(img.to_rgb32f()), ImageFormat::Hdr), ImageFormat::Hdr),
        (image_write(&rgb, ImageFormat::Pnm), ImageFormat::Pnm),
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

/// Every layout image's own encoders wrote for BMP, TGA, PNM, HDR and TIFF.
fn small_and_tiff_fixtures() -> Vec<(ImageFormat, DynamicImage, Vec<u8>)> {
    let base = DynamicImage::ImageRgba8(rgba(37, 21));
    let l8 = DynamicImage::ImageLuma8(base.to_luma8());
    let la8 = DynamicImage::ImageLumaA8(base.to_luma_alpha8());
    let rgb8 = DynamicImage::ImageRgb8(base.to_rgb8());
    let l16 = DynamicImage::ImageLuma16(base.to_luma16());
    let rgb16 = DynamicImage::ImageRgb16(base.to_rgb16());
    let rgba16 = DynamicImage::ImageRgba16(base.to_rgba16());
    let rgb32f = DynamicImage::ImageRgb32F(base.to_rgb32f());
    let rgba32f = DynamicImage::ImageRgba32F(base.to_rgba32f());
    let mut out = Vec::new();
    for img in [&l8, &la8, &rgb8, &base] {
        out.push((ImageFormat::Bmp, img.clone(), image_write(img, ImageFormat::Bmp)));
        out.push((ImageFormat::Tga, img.clone(), image_write(img, ImageFormat::Tga)));
    }
    for img in [&l8, &rgb8, &l16, &rgb16] {
        out.push((ImageFormat::Pnm, img.clone(), image_write(img, ImageFormat::Pnm)));
    }
    out.push((ImageFormat::Hdr, rgb32f.clone(), image_write(&rgb32f, ImageFormat::Hdr)));
    for img in [&l8, &rgb8, &base, &l16, &rgb16, &rgba16, &rgb32f, &rgba32f] {
        out.push((ImageFormat::Tiff, img.clone(), image_write(img, ImageFormat::Tiff)));
    }
    out
}

/// BMP, TGA, PNM and HDR (rusty_image) and TIFF (rusty_tiff) decode exactly as image 0.25's own
/// decoders did, size reads included; BMP, TGA and HDR written here read back in image as
/// image's own encoders' files did.
#[test]
fn small_formats_and_tiff_decode_like_image_and_write_alike() {
    for (f, _, data) in small_and_tiff_fixtures() {
        let theirs = image::load_from_memory_with_format(&data, f).unwrap();
        let ours = load_as(&data, f).unwrap();
        assert_eq!(ours, theirs, "{f:?} {:?}", theirs.color());
        assert_eq!(dimensions_as(&data, f).unwrap(), (37, 21), "{f:?}");
        if f != ImageFormat::Tga {
            assert_eq!(load(&data).unwrap(), theirs, "{f:?} guessed");
        }
        if matches!(f, ImageFormat::Bmp | ImageFormat::Tga | ImageFormat::Hdr) {
            let written = encode(&ours, f).unwrap();
            let back = image::load_from_memory_with_format(&written, f).unwrap();
            assert_eq!(back, image::load_from_memory_with_format(&image_write(&ours, f), f).unwrap(), "{f:?} {:?} written", ours.color());
        }
    }
    // The conversions image's encoders made before writing: 16-bit and float to 8 bits for BMP and
    // TGA, grey+alpha without alpha for BMP; HDR takes float RGB only.
    let base = DynamicImage::ImageRgba8(rgba(9, 7));
    for img in [DynamicImage::ImageRgba16(base.to_rgba16()), DynamicImage::ImageRgb32F(base.to_rgb32f()), DynamicImage::ImageLumaA8(base.to_luma_alpha8())] {
        for f in [ImageFormat::Bmp, ImageFormat::Tga] {
            let ours = image::load_from_memory_with_format(&encode(&img, f).unwrap(), f).unwrap();
            assert_eq!(ours, image::load_from_memory_with_format(&image_write(&img, f), f).unwrap(), "{f:?} {:?}", img.color());
        }
    }
    assert!(encode(&base, ImageFormat::Hdr).is_err());
    assert!(base.write_to(&mut Cursor::new(Vec::new()), ImageFormat::Hdr).is_err());
}

/// TIFFs image's decoder refused and rusty_tiff reads: palette, 16-bit float, planar CMYK and
/// 2-bit grey. Each comes back with the values written.
#[test]
fn tiffs_image_refused_now_open() {
    use rusty_tiff::encoder::{TiffEncoder, colortype as ct};
    let (w, h) = (5u32, 3u32);
    let n = (w * h) as usize;
    let write = |f: &dyn Fn(&mut Cursor<Vec<u8>>) -> rusty_tiff::TiffResult<u64>| {
        let mut file = Cursor::new(Vec::new());
        f(&mut file).unwrap();
        file.into_inner()
    };
    let indices: Vec<u8> = (0..n as u8).collect();
    let map: Vec<u16> = (0..768u32).map(|i| (i * 85) as u16).collect();
    let palette = write(&|file| {
        let mut enc = TiffEncoder::new(file)?;
        let mut page = enc.new_image::<ct::Palette8>(w, h)?;
        page.colormap(map.clone());
        page.write_data(&indices)
    });
    let ours = load_as(&palette, ImageFormat::Tiff).unwrap();
    let px = ours.as_rgb16().unwrap().get_pixel(4, 2).0;
    assert_eq!(px, [map[14], map[256 + 14], map[512 + 14]]);
    assert!(image::load_from_memory_with_format(&palette, ImageFormat::Tiff).is_err());

    let halves: Vec<u16> = (0..n * 3).map(|i| 0x3C00 + i as u16).collect();
    let half = write(&|file| TiffEncoder::new(file)?.new_image::<ct::RGB16Float>(w, h)?.write_data(&halves));
    let ours = load_as(&half, ImageFormat::Tiff).unwrap();
    assert_eq!(ours.as_rgb32f().unwrap().as_raw()[..3], [rusty_tiff::f16_to_f32(0x3C00), rusty_tiff::f16_to_f32(0x3C01), rusty_tiff::f16_to_f32(0x3C02)]);
    assert!(image::load_from_memory_with_format(&half, ImageFormat::Tiff).is_err());

    let cmyk: Vec<u8> = (0..n * 4).map(|i| (i * 17) as u8).collect();
    let chunky = write(&|file| TiffEncoder::new(file)?.new_image::<ct::CMYK8>(w, h)?.write_data(&cmyk));
    let planar = write(&|file| {
        let mut enc = TiffEncoder::new(file)?;
        let mut page = enc.new_image::<ct::CMYK8>(w, h)?;
        page.planar(true);
        page.write_data(&cmyk)
    });
    assert_eq!(load_as(&planar, ImageFormat::Tiff).unwrap(), image::load_from_memory_with_format(&chunky, ImageFormat::Tiff).unwrap());
    assert!(image::load_from_memory_with_format(&planar, ImageFormat::Tiff).is_err());

    let two_bit = write(&|file| TiffEncoder::new(file)?.new_image::<ct::Gray2>(4, 1)?.write_data(&[0b0001_1011]));
    assert_eq!(load_as(&two_bit, ImageFormat::Tiff).unwrap().as_luma8().unwrap().as_raw(), &[0, 85, 170, 255]);
}

/// Cut-short and bit-flipped BMP, TGA, PNM, HDR and TIFF files never panic, and every damaged file
/// image's decoders opened opens here too.
#[test]
fn damaged_small_and_tiff_files_recover_at_least_as_image_did() {
    let mut weaker = Vec::new();
    for (f, _, data) in small_and_tiff_fixtures() {
        let mut variants: Vec<Vec<u8>> = (1..16).map(|k| data[..data.len() * k / 16].to_vec()).collect();
        let mut seed = 0x2545_F491_4F6C_DD1Du64 ^ data.len() as u64;
        for _ in 0..48 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let mut v = data.clone();
            let at = (seed % data.len() as u64) as usize;
            v[at] ^= 1 << (seed >> 61);
            variants.push(v);
        }
        for v in variants {
            let theirs = image::load_from_memory_with_format(&v, f);
            let ours = load_as(&v, f);
            if theirs.is_ok() && ours.is_err() {
                weaker.push(format!("{f:?} {} bytes: {}", v.len(), ours.unwrap_err()));
            }
        }
    }
    assert!(weaker.is_empty(), "{weaker:#?}");
}

/// The 37 x 21 grey TIFF image 0.25's encoder writes (uncompressed, little-endian), and the byte offset of the
/// directory entry for `tag`.
fn grey_tiff_and_entry(tag: u16) -> (Vec<u8>, usize) {
    let data = image_write(&DynamicImage::ImageLuma8(DynamicImage::ImageRgba8(rgba(37, 21)).to_luma8()), ImageFormat::Tiff);
    let ifd = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
    let count = usize::from(u16::from_le_bytes(data[ifd..ifd + 2].try_into().unwrap()));
    let at = (0..count).map(|k| ifd + 2 + k * 12).find(|&at| u16::from_le_bytes(data[at..at + 2].try_into().unwrap()) == tag).unwrap();
    (data, at)
}

/// rusty_tiff 0.1.0 alone refuses `data`; the fallback opens it exactly as image's decoder does.
fn opens_through_the_fallback(data: &[u8]) {
    let rusty = rusty_tiff::Decoder::new(Cursor::new(data)).and_then(|mut d| d.read_image());
    assert!(rusty.is_err(), "rusty_tiff now reads it: the fallback can go");
    assert_eq!(tiff_reads_with_rusty_tiff(data), Some(false));
    let theirs = image::load_from_memory_with_format(data, ImageFormat::Tiff).unwrap();
    assert_eq!(load_as(data, ImageFormat::Tiff).unwrap(), theirs);
    assert_eq!(load(data).unwrap(), theirs);
    let mut seen = None;
    let checked = decode_checked(data, ImageFormat::Tiff, &Limits::default(), |w, h| {
        seen = Some((w, h));
        Ok::<(), ()>(())
    });
    assert_eq!(checked.unwrap(), theirs);
    assert_eq!(seen, Some((37, 21)));
}

/// Repro 1 (reported to rusty_tiff): one bit flipped in BitsPerSample's tag number (258 -> 259) makes a second
/// Compression entry, value 8 (Deflate), ahead of the real one (1, none). image-tiff takes the last and reads the
/// picture; rusty_tiff takes the first and inflates uncompressed strips ("incorrect header check").
#[test]
fn a_tiff_with_a_duplicate_compression_entry_opens_through_the_fallback() {
    let (mut data, at) = grey_tiff_and_entry(258);
    data[at] ^= 1;
    opens_through_the_fallback(&data);
}

/// Repro 2 (reported to rusty_tiff): RowsPerStrip's field type set to 1028 (unknown, one bit flipped in 4).
/// image-tiff skips the entry, as the TIFF specification asks; rusty_tiff refuses the file ("unknown field type").
#[test]
fn a_tiff_with_an_entry_of_an_unknown_field_type_opens_through_the_fallback() {
    let (mut data, at) = grey_tiff_and_entry(278);
    data[at + 3] ^= 4;
    opens_through_the_fallback(&data);
}

/// A clean TIFF is read by rusty_tiff, never by the fallback.
#[test]
fn a_clean_tiff_is_read_by_rusty_tiff() {
    for (f, _, data) in small_and_tiff_fixtures() {
        if f == ImageFormat::Tiff {
            assert_eq!(tiff_reads_with_rusty_tiff(&data), Some(true));
        }
    }
    let (data, _) = grey_tiff_and_entry(278);
    assert_eq!(tiff_reads_with_rusty_tiff(&data), Some(true));
    assert_eq!(tiff_reads_with_rusty_tiff(&image_write(&DynamicImage::ImageRgba8(rgba(4, 4)), ImageFormat::Png)), None);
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
