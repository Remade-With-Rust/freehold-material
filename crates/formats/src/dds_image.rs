//! DDS import: the main surface (mip 0, first array layer or cube face, first depth slice) as RGBA
//! f32.
//!
//! rusty_dds (Remade With Rust) decodes it: BC1, BC2, BC3, BC4, BC5, BC6H and BC7, and the float,
//! 16-bit, packed and legacy (D3D9) uncompressed layouts. Against dds 0.2, which MaterialCraft used
//! before, the result is bit-identical except:
//! - BC3/DXT5 colour: dds 0.2 decoded some blocks as black (it used BC1's three-colour mode,
//!   storytold/materialcraft#273); rusty_dds decodes them right;
//! - BC4 and BC5: one ulp apart on some samples (rusty_dds returns the correctly rounded quotient,
//!   dds 0.2 a reciprocal product).
//!
//! BC4 and the one-channel formats come out grey, `(r, r, r, 1)`, as dds 0.2 gave them.
//!
//! dds 0.2 still decodes:
//! - the formats rusty_dds refuses (ASTC, the YUV and 4:2:2 layouts, `R1_UNORM`, `R8G8B8_UNORM`,
//!   `R10G10B10_XR_BIAS_A2_UNORM`, `A4B4G4R4_UNORM`, RXGB, typeless layouts) and damaged files rusty_dds
//!   refuses, so each opens, or fails, exactly as it did before;
//! - signed (SNORM) formats, which dds 0.2 maps to 0..1 and rusty_dds to -1..1: MaterialCraft's
//!   pictures, normal maps included, keep dds 0.2's values;
//! - premultiplied-alpha BC2 and BC3 (DXT2, DXT4), which dds 0.2 un-premultiplies and rusty_dds
//!   returns as stored;
//! - a volume whose decode would pass 1 GiB: rusty_dds decodes every depth slice, and dds 0.2
//!   reads only the first.

use crate::{FormatError, Result};
use materialcraft_image::{Image, Kind, MAX_SIDE, srgb_to_linear};

/// A decoded main surface: width, height, RGBA f32 samples, and whether the format is float (no sRGB curve).
type Surface = (u32, u32, Vec<f32>, bool);

/// The largest decode rusty_dds is asked for (every depth slice of a volume, 16 bytes a pixel).
const MAX_DECODE_BYTES: u64 = 1 << 30;

pub(crate) fn decode(bytes: &[u8], linear: bool) -> Result<Image> {
    let (w, h, mut data, float) = match house(bytes)? {
        Some(decoded) => decoded,
        None => dds02(bytes)?,
    };
    if !linear && !float {
        for pixel in data.chunks_exact_mut(4) {
            for value in pixel.iter_mut().take(3) {
                *value = srgb_to_linear(*value);
            }
        }
    }
    Ok(Image { w, h, kind: Kind::Color, data: std::sync::Arc::new(data) })
}

fn size_error() -> FormatError {
    FormatError::Image(format!("DDS dimensions must be 1..={MAX_SIDE}"))
}

/// The main surface through rusty_dds: `None` when the file goes to dds 0.2 instead.
fn house(bytes: &[u8]) -> Result<Option<Surface>> {
    let Ok(dds) = rusty_dds::DdsView::parse(bytes) else { return Ok(None) };
    if signed(&dds) || premultiplied(&dds) {
        return Ok(None);
    }
    let (w, h) = (dds.get_width(), dds.get_height());
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err(size_error());
    }
    let depth = u64::from(dds.get_depth().max(1));
    if u64::from(w) * u64::from(h) * 16 * depth > MAX_DECODE_BYTES {
        return Ok(None);
    }
    let options = rusty_dds::DecodeOptions::new().single_channel(rusty_dds::SingleChannel::Grey);
    let Ok(img) = dds.decode_rgba_f32_with(rusty_dds::SubresourceId::new(0, 0, 0), options) else { return Ok(None) };
    let mut data = img.pixels;
    data.truncate(img.width as usize * img.height as usize * 4);
    Ok(Some((img.width, img.height, data, float_format(&dds))))
}

/// Signed formats, which dds 0.2 maps to 0..1.
fn signed(dds: &rusty_dds::DdsView<'_>) -> bool {
    use rusty_dds::DxgiFormat as X;
    matches!(
        dds.get_dxgi_format(),
        Some(X::R8G8B8A8_SNorm | X::R8G8_SNorm | X::R8_SNorm | X::R16G16B16A16_SNorm | X::R16G16_SNorm | X::R16_SNorm | X::BC4_SNorm | X::BC5_SNorm)
    )
}

/// BC2 and BC3 with premultiplied alpha (DXT2, DXT4, or a DX10 header saying so), which dds 0.2
/// un-premultiplies.
fn premultiplied(dds: &rusty_dds::DdsView<'_>) -> bool {
    use rusty_dds::{AlphaMode, D3DFormat as D, DxgiFormat as X};
    if matches!(dds.get_d3d_format(), Some(D::DXT2 | D::DXT4)) {
        return true;
    }
    dds.header10.as_ref().is_some_and(|h| {
        h.alpha_mode == AlphaMode::PreMultiplied
            && matches!(h.dxgi_format, X::BC2_Typeless | X::BC2_UNorm | X::BC2_UNorm_sRGB | X::BC3_Typeless | X::BC3_UNorm | X::BC3_UNorm_sRGB)
    })
}

/// Float formats, which dds 0.2 reports as `Precision::F32` and the sRGB curve doesn't apply to.
fn float_format(dds: &rusty_dds::DdsView<'_>) -> bool {
    use rusty_dds::{D3DFormat as D, DxgiFormat as X};
    if let Some(x) = dds.get_dxgi_format() {
        return matches!(
            x,
            X::R32G32B32A32_Float
                | X::R32G32B32_Float
                | X::R16G16B16A16_Float
                | X::R32G32_Float
                | X::R11G11B10_Float
                | X::R16G16_Float
                | X::R32_Float
                | X::R16_Float
                | X::R9G9B9E5_SharedExp
                | X::BC6H_Typeless
                | X::BC6H_UF16
                | X::BC6H_SF16
        );
    }
    matches!(dds.get_d3d_format(), Some(D::R16F | D::G16R16F | D::A16B16G16R16F | D::R32F | D::G32R32F | D::A32B32G32R32F))
}

/// The main surface through dds 0.2, as MaterialCraft read every DDS before.
fn dds02(bytes: &[u8]) -> Result<Surface> {
    let error = |message: String| FormatError::Image(message);
    let mut decoder = dds::Decoder::new(std::io::Cursor::new(bytes)).map_err(|e| error(e.to_string()))?;
    let size = decoder.main_size();
    if size.width == 0 || size.height == 0 || size.width > MAX_SIDE || size.height > MAX_SIDE {
        return Err(size_error());
    }

    let mut data = vec![0.0_f32; size.width as usize * size.height as usize * 4];
    let view =
        dds::ImageViewMut::new(bytemuck::cast_slice_mut(&mut data), size, dds::ColorFormat::RGBA_F32).ok_or_else(|| error("Invalid DDS dimensions".into()))?;
    decoder.read_surface(view).map_err(|e| error(e.to_string()))?;
    Ok((size.width, size.height, data, decoder.format().precision() == dds::Precision::F32))
}
