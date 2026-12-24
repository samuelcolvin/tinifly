//! The only call into imagequant. imagequant is why tinimage is GPL, so this module is what to replace to change that.

use imagequant::{Attributes, Error};
use rgb::RGBA8;

use crate::error::Result;

/// The colours of an image, and the index in them of each pixel.
pub struct Quantized {
    pub palette: Vec<RGBA8>,
    pub indices: Vec<u8>,
}

/// The quality to aim for, out of 100. imagequant uses as few colours as it can to reach it.
const TARGET_QUALITY: u8 = 97;
/// Below this quality the image is not quantized at all.
const MIN_QUALITY: u8 = 65;
/// imagequant judges by the average error, so for an image that is mostly flat it picks too few colours for a smooth
/// gradient. When it picks fewer than this, it runs again with this many.
const MIN_COLOURS: u32 = 64;
/// Full dithering adds noise that compresses badly, and dithering below about 0.5 leaves visible bands in gradients.
const DITHERING: f32 = 0.5;

/// Reduces an image to at most 256 colours. Returns `None` if the result would be worse than `MIN_QUALITY`.
///
/// The constants above were chosen by comparing file sizes with TinyPNG's at the same SSIMULACRA2 score.
pub fn quantize(pixels: Vec<RGBA8>, width: usize, height: usize) -> Result<Option<Quantized>> {
    let mut attributes = Attributes::new();
    attributes.set_quality(MIN_QUALITY, TARGET_QUALITY)?;
    attributes.set_speed(3)?;
    // a gamma of 0.0 means sRGB
    let mut image = attributes.new_image(pixels, width, height, 0.0)?;
    let mut result = match attributes.quantize(&mut image) {
        Ok(result) => result,
        Err(Error::QualityTooLow) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if result.palette_len() < MIN_COLOURS as usize {
        attributes.set_quality(0, 100)?;
        attributes.set_max_colors(MIN_COLOURS)?;
        result = attributes.quantize(&mut image)?;
    }
    result.set_dithering_level(DITHERING)?;
    let (palette, indices) = result.remapped(&mut image)?;
    Ok(Some(Quantized { palette, indices }))
}
