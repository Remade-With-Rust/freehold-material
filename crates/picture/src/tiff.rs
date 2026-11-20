//! TIFF through `rusty_tiff`, returning the `DynamicImage` `image` 0.25's TIFF decoder (image-tiff)
//! returned for the files it read: the first page; 8- and 16-bit grey, grey+alpha, RGB and RGBA as
//! stored; 1-bit grey expanded to 0/255; 32-bit float RGB and RGBA as `Rgb32F`/`Rgba32F`; CMYK
//! converted to RGB with image's formula.
//!
//! rusty_tiff reads more than image-tiff did, and those files now open instead of failing:
//! - palette images (rusty_tiff expands them to 16-bit RGB through the colour map);
//! - 16-bit float (rusty_tiff hands back the IEEE half bit patterns; they become `f32`);
//! - grey at 2 and 4 bits (expanded like 1-bit), and float grey (as float RGB: `image` has no
//!   float grey picture);
//! - planar CMYK (rusty_tiff interleaves every planar image itself);
//! - JPEG-compressed YCbCr (rusty_tiff converts to RGB through rusty_jpeg).
//!
//! Signed, 32-bit and 64-bit integer samples, 64-bit floats, uncompressed YCbCr and other band
//! layouts are refused, as image refused them.
//!
//! rusty_tiff's 16-bit and float samples are already native-endian, the layout `image` keeps.
//!
//! Temporarily, any TIFF rusty_tiff refuses (its directory or its pixels) goes to image's own TIFF
//! decoder, per file, so it opens, or fails, exactly as it did before the swap (the rusty_jpeg ->
//! zune-jpeg pattern). rusty_tiff 0.1.0 refuses two kinds of damaged file image-tiff opened: a
//! Deflate strip whose zlib header is damaged, and a directory entry of an unknown field type,
//! which the TIFF specification says a reader skips. Reported to rusty_tiff
//! (Remade-With-Rust/remade_ffmpeg_rs#133); the fallback goes when both are fixed.

use std::io::Cursor;

use image::error::{LimitErrorKind, UnsupportedError, UnsupportedErrorKind};
use image::{DynamicImage, ExtendedColorType, ImageError, ImageFormat, ImageResult, Limits, Luma, LumaA, Rgb, Rgba};

use crate::{buffer, check_limits, decoding, limit};

type Decoder<'a> = rusty_tiff::Decoder<Cursor<&'a [u8]>>;

fn error(e: rusty_tiff::TiffError) -> ImageError {
    match e {
        rusty_tiff::TiffError::Io(e) => ImageError::IoError(e),
        rusty_tiff::TiffError::Limits(_) => limit(LimitErrorKind::InsufficientMemory),
        rusty_tiff::TiffError::Unsupported(m) => {
            ImageError::Unsupported(UnsupportedError::from_format_and_kind(ImageFormat::Tiff.into(), UnsupportedErrorKind::GenericFeature(m)))
        }
        e => decoding(ImageFormat::Tiff, e),
    }
}

fn unsupported(what: String) -> ImageError {
    ImageError::Unsupported(UnsupportedError::from_format_and_kind(ImageFormat::Tiff.into(), UnsupportedErrorKind::GenericFeature(what)))
}

/// A TIFF decoder past the first page's directory, with `limits` applied as image applied them:
/// the decoded picture and each compressed chunk within `max_alloc`.
fn reader<'a>(data: &'a [u8], limits: &Limits) -> ImageResult<Decoder<'a>> {
    let dec = rusty_tiff::Decoder::new(Cursor::new(data)).map_err(error)?;
    let mut tiff_limits = rusty_tiff::Limits::unlimited();
    if let Some(max) = limits.max_alloc {
        let max = usize::try_from(max).unwrap_or(usize::MAX);
        tiff_limits.decoding_buffer_size = max;
        tiff_limits.intermediate_buffer_size = max;
        tiff_limits.ifd_value_size = max;
    }
    Ok(dec.with_limits(tiff_limits))
}

/// Width and height of the first page.
fn dimensions(dec: &mut Decoder<'_>) -> ImageResult<(u32, u32)> {
    dec.dimensions().map_err(error)
}

/// image's 1-bit expansion (`utils::expand_bits`), for 1, 2 and 4 bits: rows padded to a byte,
/// most significant bits first, each sample scaled to 0..=255.
fn expand_bits(bits: u8, width: u32, height: u32, packed: &[u8]) -> Vec<u8> {
    let row_bytes = (width as usize * usize::from(bits)).div_ceil(8);
    let mask = (1u8 << bits) - 1;
    let scale = 255 / mask;
    let mut out = Vec::with_capacity(width as usize * height as usize);
    for row in packed.chunks(row_bytes.max(1)).take(height as usize) {
        for x in 0..width as usize {
            let bit = x * usize::from(bits);
            let byte = row.get(bit / 8).copied().unwrap_or(0);
            let shift = 8 - usize::from(bits) - bit % 8;
            out.push(((byte >> shift) & mask) * scale);
        }
    }
    out
}

/// image's CMYK conversion for 8-bit TIFFs (`cmyk_to_rgb`), truncating as it did.
fn cmyk8(v: &[u8]) -> Vec<u8> {
    v.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[c, m, y, k]| {
            let kf = 1. - f32::from(k) / 255.;
            [((255. - f32::from(c)) * kf) as u8, ((255. - f32::from(m)) * kf) as u8, ((255. - f32::from(y)) * kf) as u8]
        })
        .collect()
}

/// image's CMYK conversion for 16-bit TIFFs (`cmyk_to_rgb16`).
fn cmyk16(v: &[u16]) -> Vec<u16> {
    v.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[c, m, y, k]| {
            let kf = 1. - f32::from(k) / 65535.;
            [((65535. - f32::from(c)) * kf) as u16, ((65535. - f32::from(m)) * kf) as u16, ((65535. - f32::from(y)) * kf) as u16]
        })
        .collect()
}

/// The first page of a TIFF whose directory `dec` has read, as a `DynamicImage`.
fn pixels(mut dec: Decoder<'_>, limits: &Limits) -> ImageResult<DynamicImage> {
    use rusty_tiff::{ColorType as T, DecodingResult as R};
    let (w, h) = dimensions(&mut dec)?;
    check_limits(limits, w, h, 0)?;
    let ct = dec.colortype().map_err(error)?;
    // Refuse before decoding what image refused, without spending the decode.
    match ct {
        T::Gray(1 | 2 | 4 | 8 | 16 | 32) | T::GrayA(8 | 16) | T::RGB(8 | 16 | 32) | T::RGBA(8 | 16 | 32) | T::CMYK(8 | 16) => {}
        other => {
            return Err(ImageError::Unsupported(UnsupportedError::from_format_and_kind(
                ImageFormat::Tiff.into(),
                UnsupportedErrorKind::Color(ExtendedColorType::Unknown(other.bit_depth().saturating_mul(other.num_samples().min(255) as u8))),
            )));
        }
    }
    let px = dec.read_image().map_err(error)?;
    let grey_float = |v: Vec<f32>| -> ImageResult<DynamicImage> {
        let rgb: Vec<f32> = v.iter().flat_map(|&g| [g, g, g]).collect();
        Ok(DynamicImage::ImageRgb32F(buffer::<Rgb<f32>>(w, h, rgb)?))
    };
    let half = |v: &[u16]| -> Vec<f32> { v.iter().map(|&b| rusty_tiff::f16_to_f32(b)).collect() };
    Ok(match (ct, px) {
        (T::Gray(b @ (1 | 2 | 4)), R::U8(v)) => DynamicImage::ImageLuma8(buffer::<Luma<u8>>(w, h, expand_bits(b, w, h, &v))?),
        (T::Gray(8), R::U8(v)) => DynamicImage::ImageLuma8(buffer::<Luma<u8>>(w, h, v)?),
        (T::Gray(16), R::U16(v)) => DynamicImage::ImageLuma16(buffer::<Luma<u16>>(w, h, v)?),
        (T::Gray(16), R::F16(v)) => grey_float(half(&v))?,
        (T::Gray(32), R::F32(v)) => grey_float(v)?,
        (T::GrayA(8), R::U8(v)) => DynamicImage::ImageLumaA8(buffer::<LumaA<u8>>(w, h, v)?),
        (T::GrayA(16), R::U16(v)) => DynamicImage::ImageLumaA16(buffer::<LumaA<u16>>(w, h, v)?),
        (T::RGB(8), R::U8(v)) => DynamicImage::ImageRgb8(buffer::<Rgb<u8>>(w, h, v)?),
        // 16-bit RGB, and palette images expanded through the colour map.
        (T::RGB(16), R::U16(v)) => DynamicImage::ImageRgb16(buffer::<Rgb<u16>>(w, h, v)?),
        (T::RGB(16), R::F16(v)) => DynamicImage::ImageRgb32F(buffer::<Rgb<f32>>(w, h, half(&v))?),
        (T::RGB(32), R::F32(v)) => DynamicImage::ImageRgb32F(buffer::<Rgb<f32>>(w, h, v)?),
        (T::RGBA(8), R::U8(v)) => DynamicImage::ImageRgba8(buffer::<Rgba<u8>>(w, h, v)?),
        (T::RGBA(16), R::U16(v)) => DynamicImage::ImageRgba16(buffer::<Rgba<u16>>(w, h, v)?),
        (T::RGBA(16), R::F16(v)) => DynamicImage::ImageRgba32F(buffer::<Rgba<f32>>(w, h, half(&v))?),
        (T::RGBA(32), R::F32(v)) => DynamicImage::ImageRgba32F(buffer::<Rgba<f32>>(w, h, v)?),
        (T::CMYK(8), R::U8(v)) => DynamicImage::ImageRgb8(buffer::<Rgb<u8>>(w, h, cmyk8(&v))?),
        (T::CMYK(16), R::U16(v)) => DynamicImage::ImageRgb16(buffer::<Rgb<u16>>(w, h, cmyk16(&v))?),
        (ct, _) => return Err(unsupported(format!("TIFF samples of {ct:?} in a layout image did not read"))),
    })
}

/// A TIFF rusty_tiff refused, decoded by image's own TIFF decoder as before the swap.
fn image_tiff(data: &[u8], limits: &Limits) -> ImageResult<DynamicImage> {
    let mut r = image::ImageReader::with_format(Cursor::new(data), ImageFormat::Tiff);
    r.limits(limits.clone());
    r.decode()
}

/// Width and height of the first page (image's decoder reads a directory rusty_tiff refuses).
pub(crate) fn size(data: &[u8]) -> ImageResult<(u32, u32)> {
    match reader(data, &Limits::default()).and_then(|mut d| dimensions(&mut d)) {
        Ok(size) => Ok(size),
        Err(_) => image::ImageReader::with_format(Cursor::new(data), ImageFormat::Tiff).into_dimensions(),
    }
}

/// The first page within `limits`.
pub(crate) fn decode(data: &[u8], limits: &Limits) -> ImageResult<DynamicImage> {
    match decode_checked(data, limits, |_, _| Ok::<(), std::convert::Infallible>(())) {
        Ok(img) => Ok(img),
        Err(crate::Refusal::Header(e) | crate::Refusal::Decode(e)) => Err(e),
        Err(crate::Refusal::Check(never)) => match never {},
    }
}

/// Decodes the first page of a TIFF after `check` has seen its size; rusty_tiff reads the directory
/// once. Whatever rusty_tiff refuses goes to image's decoder (`rusty` is set to false).
pub(crate) fn decode_checked<E>(data: &[u8], limits: &Limits, check: impl FnOnce(u32, u32) -> Result<(), E>) -> Result<DynamicImage, crate::Refusal<E>> {
    decode_checked_with(data, limits, check, &mut true)
}

pub(crate) fn decode_checked_with<E>(
    data: &[u8],
    limits: &Limits,
    check: impl FnOnce(u32, u32) -> Result<(), E>,
    rusty: &mut bool,
) -> Result<DynamicImage, crate::Refusal<E>> {
    use crate::Refusal;
    let opened = reader(data, limits).and_then(|mut d| dimensions(&mut d).map(|size| (d, size)));
    let Ok((dec, (w, h))) = opened else {
        *rusty = false;
        let (w, h) = image::ImageReader::with_format(Cursor::new(data), ImageFormat::Tiff).into_dimensions().map_err(Refusal::Header)?;
        check(w, h).map_err(Refusal::Check)?;
        return image_tiff(data, limits).map_err(Refusal::Decode);
    };
    check(w, h).map_err(Refusal::Check)?;
    match pixels(dec, limits) {
        Ok(img) => Ok(img),
        Err(_) => {
            *rusty = false;
            image_tiff(data, limits).map_err(Refusal::Decode)
        }
    }
}
