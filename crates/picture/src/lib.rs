//! Raster pictures read and written with the Remade With Rust codecs: PNG with `rusty_png`, JPEG
//! with `rusty_jpeg`, WebP with `rusty_webp` and GIF (read only) with `rusty_gif`. Every size
//! read, decode and PNG, JPEG or WebP write in MaterialCraft's own code comes through here.
//!
//! `image` stays as the pixel container (`DynamicImage`, `ImageBuffer`) and for the formats no
//! house codec covers yet (TGA, TIFF, BMP, PNM, HDR, EXR). Decoding returns what `image` 0.25's
//! own decoders returned (the same `DynamicImage` variant: 16-bit PNGs stay 16-bit, a WebP without
//! alpha is RGB, a GIF is its first frame on the full canvas, a JPEG is grey or RGB), honours the
//! same `image::Limits` and
//! reports failures as the same kind of `image::ImageError`, so everything downstream is
//! unchanged. PNG is written with the settings `image` used (fast deflate, adaptive filter), JPEG
//! at 4:4:4 as `image`'s encoder wrote it, WebP lossless.
//!
//! JPEG pixels differ from `image`'s (zune-jpeg) by a few levels: the two decoders round the IDCT
//! and the chroma upsampling differently. rusty_jpeg refuses a JPEG whose entropy-coded data is
//! damaged, which zune-jpeg conceals; such a file (a bad Huffman code, or data that still ends
//! early with an end-of-image marker added) goes to `image` instead, so it opens as it did before.
//!
//! Adapted from VectorCraft's house `vectorcraft-picture` (the same codecs and fallbacks), by way of
//! TextureCraft's `texturecraft-picture`.

use std::io::Cursor;

use image::error::{
    DecodingError, EncodingError, ImageFormatHint, LimitError, LimitErrorKind, ParameterError, ParameterErrorKind, UnsupportedError, UnsupportedErrorKind,
};
use image::{
    ColorType, DynamicImage, EncodableLayout, ExtendedColorType, ImageBuffer, ImageError, ImageFormat, ImageResult, Limits, Luma, LumaA, Pixel,
    PixelWithColorType, Rgb, Rgba,
};

fn decoding(format: ImageFormat, e: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> ImageError {
    ImageError::Decoding(DecodingError::new(ImageFormatHint::Exact(format), e))
}

fn encoding(format: ImageFormat, e: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> ImageError {
    ImageError::Encoding(EncodingError::new(ImageFormatHint::Exact(format), e))
}

fn limit(kind: LimitErrorKind) -> ImageError {
    ImageError::Limits(LimitError::from_kind(kind))
}

fn unknown_format() -> ImageError {
    ImageError::Unsupported(UnsupportedError::from_format_and_kind(ImageFormatHint::Unknown, UnsupportedErrorKind::Format(ImageFormatHint::Unknown)))
}

fn bad_size() -> ImageError {
    ImageError::Parameter(ParameterError::from_kind(ParameterErrorKind::DimensionMismatch))
}

fn unsupported_color(format: ImageFormat, color: ExtendedColorType) -> ImageError {
    ImageError::Unsupported(UnsupportedError::from_format_and_kind(ImageFormatHint::Exact(format), UnsupportedErrorKind::Color(color)))
}

/// The format of encoded picture `data`, from its first bytes (`image::guess_format`).
pub fn format(data: &[u8]) -> Option<ImageFormat> {
    image::guess_format(data).ok()
}

/// Width and height from the picture's header, without decoding its pixels: the replacement for
/// `ImageReader::new(..).with_guessed_format()?.into_dimensions()`.
pub fn dimensions(data: &[u8]) -> ImageResult<(u32, u32)> {
    match format(data) {
        Some(f) => dimensions_as(data, f),
        None => Err(unknown_format()),
    }
}

/// [`dimensions`] of `data` read as `format`: the replacement for
/// `ImageReader::with_format(..).into_dimensions()`.
pub fn dimensions_as(data: &[u8], format: ImageFormat) -> ImageResult<(u32, u32)> {
    match format {
        ImageFormat::Png => {
            let reader = png_reader(data, &Limits::default())?;
            Ok((reader.info().width, reader.info().height))
        }
        ImageFormat::Gif => {
            let dec = rusty_gif::DecodeOptions::new().read_info(Cursor::new(data)).map_err(|e| decoding(ImageFormat::Gif, e))?;
            Ok((u32::from(dec.width()), u32::from(dec.height())))
        }
        ImageFormat::WebP => Ok(rusty_webp::WebPDecoder::new(Cursor::new(data)).map_err(|e| decoding(ImageFormat::WebP, e))?.dimensions()),
        ImageFormat::Jpeg => jpeg_info(data).map(|i| (u32::from(i.width), u32::from(i.height))),
        f => image::ImageReader::with_format(Cursor::new(data), f).into_dimensions(),
    }
}

/// A PNG reader past the chunks before the pixel data (palette, transparency, ICC and the rest),
/// as `image` read it: samples below 8 bits expanded to 8, palette to RGB(A), transparency to
/// alpha, 16-bit samples kept.
fn png_reader<'a>(data: &'a [u8], limits: &Limits) -> ImageResult<rusty_png::Reader<Cursor<&'a [u8]>>> {
    let max_bytes = usize::try_from(limits.max_alloc.unwrap_or(u64::MAX)).unwrap_or(usize::MAX);
    let mut dec = rusty_png::Decoder::new_with_limits(Cursor::new(data), rusty_png::Limits { bytes: max_bytes });
    dec.set_transformations(rusty_png::Transformations::EXPAND);
    dec.read_info().map_err(png_error)
}

fn png_error(e: rusty_png::DecodingError) -> ImageError {
    match e {
        rusty_png::DecodingError::IoError(e) => ImageError::IoError(e),
        rusty_png::DecodingError::LimitsExceeded => limit(LimitErrorKind::InsufficientMemory),
        e => decoding(ImageFormat::Png, e),
    }
}

/// Decodes a picture of any format `image` reads, guessed from its first bytes, within `limits`
/// (width, height and allocation caps, as `image::ImageReader::limits` applied them).
pub fn decode(data: &[u8], limits: &Limits) -> ImageResult<DynamicImage> {
    match format(data) {
        Some(f) => decode_as(data, f, limits),
        None => Err(unknown_format()),
    }
}

/// [`decode`] with `image`'s default limits: the replacement for `image::load_from_memory`.
pub fn load(data: &[u8]) -> ImageResult<DynamicImage> {
    decode(data, &Limits::default())
}

/// Decodes `data` as a picture of `format` within `limits`: the replacement for
/// `image::ImageReader::with_format(..).decode()` and `image::load_from_memory_with_format`.
pub fn decode_as(data: &[u8], format: ImageFormat, limits: &Limits) -> ImageResult<DynamicImage> {
    match format {
        ImageFormat::Png => decode_png(data, limits),
        ImageFormat::WebP => decode_webp(data, limits),
        ImageFormat::Gif => decode_gif(data, limits),
        ImageFormat::Jpeg => decode_jpeg(data, limits),
        f => {
            let mut reader = image::ImageReader::with_format(Cursor::new(data), f);
            reader.limits(limits.clone());
            reader.decode()
        }
    }
}

/// [`decode_as`] with `image`'s default limits.
pub fn load_as(data: &[u8], format: ImageFormat) -> ImageResult<DynamicImage> {
    decode_as(data, format, &Limits::default())
}

fn check_limits(limits: &Limits, width: u32, height: u32, bytes: u64) -> ImageResult<()> {
    limits.check_dimensions(width, height)?;
    if limits.max_alloc.is_some_and(|m| bytes > m) {
        return Err(limit(LimitErrorKind::InsufficientMemory));
    }
    Ok(())
}

fn buffer<P: Pixel>(width: u32, height: u32, data: Vec<P::Subpixel>) -> ImageResult<ImageBuffer<P, Vec<P::Subpixel>>> {
    ImageBuffer::from_raw(width, height, data).ok_or_else(bad_size)
}

/// A PNG (only) within `limits`, as `image` decoded it.
fn decode_png(data: &[u8], limits: &Limits) -> ImageResult<DynamicImage> {
    use rusty_png::{BitDepth, ColorType};
    let mut reader = png_reader(data, limits)?;
    let (color, depth) = reader.output_color_type();
    let (width, height) = (reader.info().width, reader.info().height);
    check_limits(limits, width, height, reader.output_buffer_size() as u64)?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let out = reader.next_frame(&mut buf).map_err(png_error)?;
    buf.truncate(out.buffer_size());
    Ok(match (color, depth) {
        (ColorType::Grayscale, BitDepth::Eight) => DynamicImage::ImageLuma8(buffer::<Luma<u8>>(width, height, buf)?),
        (ColorType::GrayscaleAlpha, BitDepth::Eight) => DynamicImage::ImageLumaA8(buffer::<LumaA<u8>>(width, height, buf)?),
        (ColorType::Rgb, BitDepth::Eight) => DynamicImage::ImageRgb8(buffer::<Rgb<u8>>(width, height, buf)?),
        (ColorType::Rgba, BitDepth::Eight) => DynamicImage::ImageRgba8(buffer::<Rgba<u8>>(width, height, buf)?),
        (color, BitDepth::Sixteen) => {
            // PNG samples are big-endian; image keeps them as native u16.
            let samples: Vec<u16> = buf.as_chunks::<2>().0.iter().map(|&c| u16::from_be_bytes(c)).collect();
            match color {
                ColorType::Grayscale => DynamicImage::ImageLuma16(buffer::<Luma<u16>>(width, height, samples)?),
                ColorType::GrayscaleAlpha => DynamicImage::ImageLumaA16(buffer::<LumaA<u16>>(width, height, samples)?),
                ColorType::Rgb => DynamicImage::ImageRgb16(buffer::<Rgb<u16>>(width, height, samples)?),
                ColorType::Rgba => DynamicImage::ImageRgba16(buffer::<Rgba<u16>>(width, height, samples)?),
                other => return Err(decoding(ImageFormat::Png, format!("unsupported colour type {other:?}"))),
            }
        }
        (other, depth) => return Err(decoding(ImageFormat::Png, format!("unsupported colour type {other:?} at {depth:?}"))),
    })
}

/// The first frame of a GIF on its full canvas as RGBA (what `image`'s GIF decoder returned):
/// the frame at its offset, transparent black around it, transparent pixels keeping their
/// palette colour with alpha 0.
fn decode_gif(data: &[u8], limits: &Limits) -> ImageResult<DynamicImage> {
    let gif = |e: rusty_gif::DecodingError| decoding(ImageFormat::Gif, e);
    let mut opts = rusty_gif::DecodeOptions::new();
    opts.set_color_output(rusty_gif::ColorOutput::RGBA);
    let mut dec = opts.read_info(Cursor::new(data)).map_err(gif)?;
    let (width, height) = (u32::from(dec.width()), u32::from(dec.height()));
    check_limits(limits, width, height, u64::from(width) * u64::from(height) * 4)?;
    let (cw, ch) = (width as usize, height as usize);
    let mut canvas = vec![0u8; cw * ch * 4];
    let frame = dec.read_next_frame().map_err(gif)?.ok_or_else(|| decoding(ImageFormat::Gif, "GIF without a frame"))?;
    let (fl, ft, fw) = (usize::from(frame.left), usize::from(frame.top), usize::from(frame.width));
    if fw > 0 {
        for (y, row) in frame.buffer.chunks_exact(fw * 4).enumerate() {
            let cy = ft + y;
            if cy >= ch {
                break;
            }
            let n = fw.min(cw.saturating_sub(fl));
            let at = (cy * cw + fl) * 4;
            if let (Some(dst), Some(src)) = (canvas.get_mut(at..at + n * 4), row.get(..n * 4)) {
                dst.copy_from_slice(src);
            }
        }
    }
    Ok(DynamicImage::ImageRgba8(buffer::<Rgba<u8>>(width, height, canvas)?))
}

/// A WebP (still, or an animation's first frame): RGBA with alpha, RGB without.
fn decode_webp(data: &[u8], limits: &Limits) -> ImageResult<DynamicImage> {
    let webp = |e: rusty_webp::DecodingError| decoding(ImageFormat::WebP, e);
    let mut dec = rusty_webp::WebPDecoder::new(Cursor::new(data)).map_err(webp)?;
    let (width, height) = dec.dimensions();
    let alpha = dec.has_alpha();
    let len = dec.output_buffer_size().ok_or_else(|| limit(LimitErrorKind::InsufficientMemory))?;
    check_limits(limits, width, height, len as u64)?;
    let mut buf = vec![0u8; len];
    dec.read_image(&mut buf).map_err(webp)?;
    Ok(if alpha { DynamicImage::ImageRgba8(buffer::<Rgba<u8>>(width, height, buf)?) } else { DynamicImage::ImageRgb8(buffer::<Rgb<u8>>(width, height, buf)?) })
}

/// Whether rusty_jpeg gave up on damaged data that zune-jpeg (`image`) conceals: a bad Huffman
/// code in the entropy-coded data, or data that ends before the picture does.
fn damaged_jpeg(e: &rusty_jpeg::decode::Error) -> bool {
    match e {
        rusty_jpeg::decode::Error::UnexpectedEof => true,
        rusty_jpeg::decode::Error::Format(m) => m == "failed to decode huffman code",
        _ => false,
    }
}

fn jpeg_error(e: rusty_jpeg::decode::Error) -> ImageError {
    match e {
        rusty_jpeg::decode::Error::Io(e) => ImageError::IoError(e),
        e => decoding(ImageFormat::Jpeg, e),
    }
}

/// A JPEG's header: (width, height, pixel format), without decoding the pixels.
fn jpeg_info(data: &[u8]) -> ImageResult<rusty_jpeg::decode::ImageInfo> {
    let mut dec = rusty_jpeg::decode::Decoder::new(data);
    dec.read_info().map_err(jpeg_error)?;
    dec.info().ok_or_else(|| decoding(ImageFormat::Jpeg, "JPEG without a frame"))
}

/// The message rusty_jpeg is given when a JPEG's header is over the caller's limits.
const OVER_LIMITS: &str = "JPEG over the decoding limits";

/// `data` decoded by rusty_jpeg, retried with an end-of-image marker added when it is cut short
/// (often only that marker is missing), as zune-jpeg read such files.
fn jpeg_pixels(data: &[u8], limits: &Limits) -> Result<(Vec<u8>, rusty_jpeg::decode::ImageInfo), rusty_jpeg::decode::Error> {
    use rusty_jpeg::decode::{Decoder, Error, PixelFormat};
    let run = |bytes: &[u8]| -> Result<(Vec<u8>, rusty_jpeg::decode::ImageInfo), Error> {
        let mut dec = Decoder::new(bytes);
        dec.read_info()?;
        if let Some(info) = dec.info() {
            let per = match info.pixel_format {
                PixelFormat::L8 => 1,
                PixelFormat::L16 => 2,
                PixelFormat::RGB24 => 3,
                PixelFormat::CMYK32 => 4,
            };
            let bytes = u64::from(info.width) * u64::from(info.height) * per;
            if limits.check_dimensions(u32::from(info.width), u32::from(info.height)).is_err() || limits.max_alloc.is_some_and(|m| bytes > m) {
                return Err(Error::Format(OVER_LIMITS.into()));
            }
        }
        if let Some(max) = limits.max_alloc {
            dec.set_max_decoding_buffer_size(usize::try_from(max).unwrap_or(usize::MAX));
        }
        let pixels = dec.decode()?;
        let info = dec.info().ok_or_else(|| Error::Format("JPEG without a frame".into()))?;
        Ok((pixels, info))
    };
    match run(data) {
        Err(Error::UnexpectedEof) => {
            let mut padded = Vec::with_capacity(data.len() + 2);
            padded.extend_from_slice(data);
            padded.extend_from_slice(&[0xFF, 0xD9]);
            run(&padded)
        }
        other => other,
    }
}

/// A JPEG as `image` 0.25 returned it: grey stays grey, colour (YCbCr, RGB, CMYK, YCCK) is RGB.
/// Like `image`, a file cut short still opens. A file whose entropy-coded data rusty_jpeg refuses
/// as damaged goes to `image` (zune-jpeg), which conceals the damage, as it did before; any
/// other error is the picture's.
fn decode_jpeg(data: &[u8], limits: &Limits) -> ImageResult<DynamicImage> {
    use rusty_jpeg::decode::PixelFormat;
    let info = jpeg_info(data)?;
    check_limits(limits, u32::from(info.width), u32::from(info.height), 0)?;
    let (pixels, info) = match jpeg_pixels(data, limits) {
        Ok(d) => d,
        Err(e) if damaged_jpeg(&e) => {
            let mut reader = image::ImageReader::with_format(Cursor::new(data), ImageFormat::Jpeg);
            reader.limits(limits.clone());
            return reader.decode();
        }
        Err(rusty_jpeg::decode::Error::Format(m)) if m == OVER_LIMITS => return Err(limit(LimitErrorKind::InsufficientMemory)),
        Err(e) => return Err(jpeg_error(e)),
    };
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    Ok(match info.pixel_format {
        PixelFormat::L8 => DynamicImage::ImageLuma8(buffer::<Luma<u8>>(width, height, pixels)?),
        PixelFormat::L16 => {
            let samples: Vec<u16> = pixels.as_chunks::<2>().0.iter().map(|&c| u16::from_ne_bytes(c)).collect();
            DynamicImage::ImageLuma16(buffer::<Luma<u16>>(width, height, samples)?)
        }
        PixelFormat::RGB24 => DynamicImage::ImageRgb8(buffer::<Rgb<u8>>(width, height, pixels)?),
        PixelFormat::CMYK32 => {
            // Ink amounts (0 = no ink), converted to RGB without a profile as zune-jpeg did.
            let rgb = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|&[c, m, y, k]| {
                    let k = 255 - u32::from(k);
                    let f = |ink: u8| ((255 - u32::from(ink)) * k / 255) as u8;
                    [f(c), f(m), f(y)]
                })
                .collect();
            DynamicImage::ImageRgb8(buffer::<Rgb<u8>>(width, height, rgb)?)
        }
    })
}

fn expect_len(width: u32, height: u32, color: ExtendedColorType, pixels: &[u8]) -> ImageResult<()> {
    let expected = u64::from(width) * u64::from(height) * u64::from(color.bits_per_pixel()) / 8;
    if pixels.len() as u64 != expected {
        return Err(bad_size());
    }
    Ok(())
}

/// Writes 8-bit grey or RGB `pixels` as a baseline JPEG at `quality` (1-100), as `image` 0.25's
/// `JpegEncoder` wrote them: chroma at full resolution (4:4:4), with `icc` as the ICC profile
/// (APP2 `ICC_PROFILE` segments) when given.
pub fn jpeg_bytes(width: u32, height: u32, color: ExtendedColorType, pixels: &[u8], quality: u8, icc: Option<&[u8]>) -> ImageResult<Vec<u8>> {
    let ct = match color {
        ExtendedColorType::L8 => rusty_jpeg::encode::ColorType::Luma,
        ExtendedColorType::Rgb8 => rusty_jpeg::encode::ColorType::Rgb,
        other => return Err(unsupported_color(ImageFormat::Jpeg, other)),
    };
    let (Ok(w), Ok(h)) = (u16::try_from(width), u16::try_from(height)) else {
        return Err(limit(LimitErrorKind::DimensionError));
    };
    expect_len(width, height, color, pixels)?;
    let mut out = Vec::new();
    let mut enc = rusty_jpeg::encode::Encoder::new(&mut out, quality.clamp(1, 100));
    enc.set_sampling_factor(rusty_jpeg::encode::SamplingFactor::R_4_4_4);
    if let Some(p) = icc {
        enc.add_icc_profile(p).map_err(|e| encoding(ImageFormat::Jpeg, e))?;
    }
    enc.encode(pixels, w, h, ct).map_err(|e| encoding(ImageFormat::Jpeg, e))?;
    Ok(out)
}

/// Writes `pixels` (laid out as `image` lays out `color`: 16-bit samples native-endian) as a PNG
/// with the settings `image` 0.25 used by default (fast deflate, adaptive filter): 8- and 16-bit
/// grey, grey+alpha, RGB and RGBA, the colour types `image`'s PNG encoder accepted. `icc` is
/// written as the PNG's ICC profile (its `iCCP` chunk) when given, as `PngEncoder::set_icc_profile`
/// wrote it.
pub fn png_bytes_with_icc(width: u32, height: u32, color: ExtendedColorType, pixels: &[u8], icc: Option<&[u8]>) -> ImageResult<Vec<u8>> {
    use rusty_png::{BitDepth, ColorType};
    let (ct, depth) = match color {
        ExtendedColorType::L8 => (ColorType::Grayscale, BitDepth::Eight),
        ExtendedColorType::La8 => (ColorType::GrayscaleAlpha, BitDepth::Eight),
        ExtendedColorType::Rgb8 => (ColorType::Rgb, BitDepth::Eight),
        ExtendedColorType::Rgba8 => (ColorType::Rgba, BitDepth::Eight),
        ExtendedColorType::L16 => (ColorType::Grayscale, BitDepth::Sixteen),
        ExtendedColorType::La16 => (ColorType::GrayscaleAlpha, BitDepth::Sixteen),
        ExtendedColorType::Rgb16 => (ColorType::Rgb, BitDepth::Sixteen),
        ExtendedColorType::Rgba16 => (ColorType::Rgba, BitDepth::Sixteen),
        other => return Err(unsupported_color(ImageFormat::Png, other)),
    };
    expect_len(width, height, color, pixels)?;
    let png = |e: rusty_png::EncodingError| match e {
        rusty_png::EncodingError::IoError(e) => ImageError::IoError(e),
        e => encoding(ImageFormat::Png, e),
    };
    let mut out = Vec::new();
    let mut info = rusty_png::Info::with_size(width, height);
    info.color_type = ct;
    info.bit_depth = depth;
    info.icc_profile = icc.map(|p| std::borrow::Cow::Owned(p.to_vec()));
    let mut enc = rusty_png::Encoder::with_info(&mut out, info).map_err(png)?;
    enc.set_compression(rusty_png::Compression::Fast);
    enc.set_adaptive_filter(rusty_png::AdaptiveFilterType::Adaptive);
    let mut writer = enc.write_header().map_err(png)?;
    if depth == BitDepth::Sixteen {
        // PNG samples are big-endian.
        let be: Vec<u8> = pixels.as_chunks::<2>().0.iter().flat_map(|&c| u16::from_ne_bytes(c).to_be_bytes()).collect();
        writer.write_image_data(&be).map_err(png)?;
    } else {
        writer.write_image_data(pixels).map_err(png)?;
    }
    writer.finish().map_err(png)?;
    Ok(out)
}

/// PNG bytes of `width` × `height` pixels of `color`, without an ICC profile.
pub fn png_bytes(width: u32, height: u32, color: ExtendedColorType, pixels: &[u8]) -> ImageResult<Vec<u8>> {
    png_bytes_with_icc(width, height, color, pixels, None)
}

/// An image that can be written as PNG: the replacement for `write_to(.., ImageFormat::Png)` on a
/// `DynamicImage` or an `ImageBuffer`.
pub trait ToPng {
    /// The image as PNG bytes, written as `image` 0.25 wrote them (fast deflate, adaptive filter).
    fn to_png(&self) -> ImageResult<Vec<u8>>;
}

impl ToPng for DynamicImage {
    fn to_png(&self) -> ImageResult<Vec<u8>> {
        png_bytes(self.width(), self.height(), self.color().into(), self.as_bytes())
    }
}

impl<P, C> ToPng for ImageBuffer<P, C>
where
    P: PixelWithColorType,
    [P::Subpixel]: EncodableLayout,
    C: std::ops::Deref<Target = [P::Subpixel]>,
{
    fn to_png(&self) -> ImageResult<Vec<u8>> {
        let samples: &[P::Subpixel] = self;
        png_bytes(self.width(), self.height(), P::COLOR_TYPE, samples.as_bytes())
    }
}

/// 8-bit grey, grey+alpha, RGB or RGBA as a lossless WebP (what `image`'s `WebPEncoder` wrote;
/// rusty_webp's encoder finds more redundancy, so the bytes differ and the pixels don't), with
/// `icc` as its ICC profile when given.
pub fn webp_bytes(width: u32, height: u32, color: ExtendedColorType, pixels: &[u8], icc: Option<&[u8]>) -> ImageResult<Vec<u8>> {
    let ct = match color {
        ExtendedColorType::L8 => rusty_webp::ColorType::L8,
        ExtendedColorType::La8 => rusty_webp::ColorType::La8,
        ExtendedColorType::Rgb8 => rusty_webp::ColorType::Rgb8,
        ExtendedColorType::Rgba8 => rusty_webp::ColorType::Rgba8,
        other => return Err(unsupported_color(ImageFormat::WebP, other)),
    };
    expect_len(width, height, color, pixels)?;
    let mut out = Vec::new();
    let mut enc = rusty_webp::WebPEncoder::new(&mut out);
    if let Some(p) = icc {
        enc.set_icc_profile(p.to_vec());
    }
    enc.encode(pixels, width, height, ct).map_err(|e| match e {
        rusty_webp::EncodingError::IoError(e) => ImageError::IoError(e),
        e => encoding(ImageFormat::WebP, e),
    })?;
    Ok(out)
}

/// `img` encoded as `format`, converted first as `DynamicImage::write_to` converted it for that
/// format's encoder: the replacement for `write_to(.., format)`. PNG, JPEG and WebP are written
/// here; other formats by `image`.
pub fn encode(img: &DynamicImage, format: ImageFormat) -> ImageResult<Vec<u8>> {
    match format {
        ImageFormat::Png => img.to_png(),
        ImageFormat::WebP => {
            let img = to_8bit(img);
            webp_bytes(img.width(), img.height(), img.color().into(), img.as_bytes(), None)
        }
        ImageFormat::Jpeg => {
            // As image's JPEG encoder converted it: grey stays grey, everything else is RGB, at
            // image's default quality.
            let img: DynamicImage = match img.color() {
                ColorType::L8 | ColorType::Rgb8 => img.clone(),
                ColorType::La8 | ColorType::L16 | ColorType::La16 => img.to_luma8().into(),
                _ => img.to_rgb8().into(),
            };
            jpeg_bytes(img.width(), img.height(), img.color().into(), img.as_bytes(), 75, None)
        }
        f => {
            let mut out = Vec::new();
            img.write_to(&mut Cursor::new(&mut out), f)?;
            Ok(out)
        }
    }
}

/// `img` at 8 bits per sample, as `image`'s WebP encoder converted it before writing.
fn to_8bit(img: &DynamicImage) -> std::borrow::Cow<'_, DynamicImage> {
    use std::borrow::Cow;
    match img.color() {
        ColorType::L8 | ColorType::La8 | ColorType::Rgb8 | ColorType::Rgba8 => Cow::Borrowed(img),
        ColorType::L16 => Cow::Owned(img.to_luma8().into()),
        ColorType::La16 => Cow::Owned(img.to_luma_alpha8().into()),
        ColorType::Rgb16 | ColorType::Rgb32F => Cow::Owned(img.to_rgb8().into()),
        _ => Cow::Owned(img.to_rgba8().into()),
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
