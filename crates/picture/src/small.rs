//! BMP, TGA, Radiance HDR and PNM through `rusty_image`, returning what `image` 0.25's own
//! decoders returned for the same file (rusty_image matches them byte for byte, including the
//! choice of pixel layout: a 32-bit `BI_RGB` BMP is RGB, an HDR is `Rgb32F`).
//!
//! rusty_image decodes from a byte slice with no reader and no limits object: the size is read
//! from the header first (`rusty_image::probe`, or TGA's header fields, since TGA has no
//! signature) so the caller's check and `image::Limits` see it before any pixel is decoded, as
//! `image` checked them. rusty_image refuses anything over 1 GiB decoded on its own.

use image::error::{LimitErrorKind, UnsupportedError, UnsupportedErrorKind};
use image::{DynamicImage, ImageError, ImageFormat, ImageResult, Limits, Luma, LumaA, Rgb, Rgba};

use crate::{buffer, check_limits, decoding, encoding, limit};

/// The rusty_image format for an `image` format it covers.
pub(crate) fn format(f: ImageFormat) -> Option<rusty_image::Format> {
    Some(match f {
        ImageFormat::Bmp => rusty_image::Format::Bmp,
        ImageFormat::Tga => rusty_image::Format::Tga,
        ImageFormat::Hdr => rusty_image::Format::Hdr,
        ImageFormat::Pnm => rusty_image::Format::Pnm,
        _ => return None,
    })
}

fn error(f: ImageFormat, e: rusty_image::Error) -> ImageError {
    match e {
        rusty_image::Error::Unsupported(m) => {
            ImageError::Unsupported(UnsupportedError::from_format_and_kind(f.into(), UnsupportedErrorKind::GenericFeature(m)))
        }
        e => decoding(f, e),
    }
}

/// Width and height from the header alone.
pub(crate) fn dimensions(data: &[u8], f: ImageFormat, rf: rusty_image::Format) -> ImageResult<(u32, u32)> {
    if rf == rusty_image::Format::Tga {
        // TGA has no signature: MaterialCraft reads a file no other format claims as TGA, so the
        // size comes from the header fields, as image's TGA decoder read them.
        let field = |at: usize| data.get(at..at + 2).map(|b| u32::from(u16::from_le_bytes([b[0], b[1]])));
        return match (field(12), field(14), data.len() >= 18) {
            (Some(w), Some(h), true) => Ok((w, h)),
            _ => Err(decoding(f, "TGA header cut short")),
        };
    }
    match rusty_image::probe(data) {
        Some((pf, w, h)) if pf == rf => Ok((w, h)),
        // rusty_image 0.1.0's probe misses some headers its decoder reads (a PAM whose pixels
        // aren't valid UTF-8 within its first 4 KiB); the decoder has the last word.
        _ => rusty_image::decode_as(data, rf).map(|img| (img.width, img.height)).map_err(|e| error(f, e)),
    }
}

/// Decodes `data` as `f` after `check` has seen the size, within `limits`.
pub(crate) fn decode_checked<E>(
    data: &[u8],
    f: ImageFormat,
    rf: rusty_image::Format,
    limits: &Limits,
    check: impl FnOnce(u32, u32) -> Result<(), E>,
) -> Result<DynamicImage, crate::Refusal<E>> {
    use crate::Refusal;
    let header = match rf {
        rusty_image::Format::Tga => Some(dimensions(data, f, rf).map_err(Refusal::Header)?),
        _ => rusty_image::probe(data).filter(|(pf, _, _)| *pf == rf).map(|(_, w, h)| (w, h)),
    };
    // A header probe missed is checked once decoded: rusty_image refuses anything over 1 GiB
    // decoded on its own, before allocating it.
    let check = if let Some((w, h)) = header {
        check(w, h).map_err(Refusal::Check)?;
        check_limits(limits, w, h, 0).map_err(Refusal::Decode)?;
        None
    } else {
        Some(check)
    };
    let img = rusty_image::decode_as(data, rf).map_err(|e| Refusal::Decode(error(f, e)))?;
    if let Some(check) = check {
        check(img.width, img.height).map_err(Refusal::Check)?;
    }
    check_limits(limits, img.width, img.height, img.pixels.len() as u64).map_err(Refusal::Decode)?;
    to_dynamic(f, img).map_err(Refusal::Decode)
}

/// rusty_image's pixels as the `DynamicImage` image 0.25 gave for the same file.
fn to_dynamic(f: ImageFormat, img: rusty_image::Image) -> ImageResult<DynamicImage> {
    use rusty_image::PixelFormat as P;
    let (w, h) = (img.width, img.height);
    let u16s = |img: &rusty_image::Image| img.as_u16().ok_or_else(|| decoding(f, "16-bit samples expected"));
    let f32s = |img: &rusty_image::Image| img.as_f32().ok_or_else(|| decoding(f, "float samples expected"));
    Ok(match img.format {
        P::L8 => DynamicImage::ImageLuma8(buffer::<Luma<u8>>(w, h, img.pixels)?),
        P::La8 => DynamicImage::ImageLumaA8(buffer::<LumaA<u8>>(w, h, img.pixels)?),
        P::Rgb8 => DynamicImage::ImageRgb8(buffer::<Rgb<u8>>(w, h, img.pixels)?),
        P::Rgba8 => DynamicImage::ImageRgba8(buffer::<Rgba<u8>>(w, h, img.pixels)?),
        P::L16 => DynamicImage::ImageLuma16(buffer::<Luma<u16>>(w, h, u16s(&img)?)?),
        P::La16 => DynamicImage::ImageLumaA16(buffer::<LumaA<u16>>(w, h, u16s(&img)?)?),
        P::Rgb16 => DynamicImage::ImageRgb16(buffer::<Rgb<u16>>(w, h, u16s(&img)?)?),
        P::Rgba16 => DynamicImage::ImageRgba16(buffer::<Rgba<u16>>(w, h, u16s(&img)?)?),
        P::Rgb32F => DynamicImage::ImageRgb32F(buffer::<Rgb<f32>>(w, h, f32s(&img)?)?),
        P::Rgba32F => DynamicImage::ImageRgba32F(buffer::<Rgba<f32>>(w, h, f32s(&img)?)?),
    })
}

/// `img` written as BMP, TGA or HDR by rusty_image, converted first as `DynamicImage::write_to`
/// converted it for image's encoder of that format:
/// - BMP and TGA take 8-bit grey, grey+alpha, RGB and RGBA (16-bit and float go to 8 bits). BMP
///   drops alpha from grey+alpha, as image's BMP encoder did; RGBA is a 32-bit BMP with alpha.
/// - HDR takes `Rgb32F` only, and refuses anything else, as image's HDR encoder did.
///
/// TGA is RLE-compressed, as image wrote it. The bytes differ from image's; the pixels don't.
pub(crate) fn encode(img: &DynamicImage, f: ImageFormat, rf: rusty_image::Format) -> ImageResult<Vec<u8>> {
    use image::ColorType as C;
    use rusty_image::PixelFormat as P;
    let converted: std::borrow::Cow<'_, DynamicImage> = match (rf, img.color()) {
        (rusty_image::Format::Hdr, _) => std::borrow::Cow::Borrowed(img),
        (rusty_image::Format::Bmp, C::La8) => std::borrow::Cow::Owned(img.to_luma8().into()),
        (rusty_image::Format::Bmp, C::La16) => std::borrow::Cow::Owned(img.to_luma8().into()),
        (_, C::L8 | C::La8 | C::Rgb8 | C::Rgba8) => std::borrow::Cow::Borrowed(img),
        (_, C::L16) => std::borrow::Cow::Owned(img.to_luma8().into()),
        (_, C::La16) => std::borrow::Cow::Owned(img.to_luma_alpha8().into()),
        (_, C::Rgb16 | C::Rgb32F) => std::borrow::Cow::Owned(img.to_rgb8().into()),
        _ => std::borrow::Cow::Owned(img.to_rgba8().into()),
    };
    let img = converted.as_ref();
    let pf = match img.color() {
        C::L8 => P::L8,
        C::La8 => P::La8,
        C::Rgb8 => P::Rgb8,
        C::Rgba8 => P::Rgba8,
        C::Rgb32F => P::Rgb32F,
        other => return Err(crate::unsupported_color(f, other.into())),
    };
    if rf == rusty_image::Format::Tga && (img.width() > u32::from(u16::MAX) || img.height() > u32::from(u16::MAX)) {
        // TGA stores its size in 16 bits (image's TGA encoder refused the same way).
        return Err(limit(LimitErrorKind::DimensionError));
    }
    let pixels = img.as_bytes().to_vec();
    let src = rusty_image::Image::new(img.width(), img.height(), pf, pixels).map_err(|e| encoding(f, e))?;
    rusty_image::encode(&src, rf).map_err(|e| match e {
        rusty_image::Error::Unsupported(m) => {
            ImageError::Unsupported(UnsupportedError::from_format_and_kind(f.into(), UnsupportedErrorKind::GenericFeature(m)))
        }
        e => encoding(f, e),
    })
}
