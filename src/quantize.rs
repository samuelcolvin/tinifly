//! The only call into imagequant. imagequant is why minifly is GPL, so this module is what to replace to change that.

use imagequant::{Attributes, Error};
use rgb::RGBA8;

use crate::error::Result;

/// The colours of an image, and the index in them of each pixel.
pub struct Quantized {
    pub palette: Vec<RGBA8>,
    pub indices: Vec<u8>,
}

/// Reduces an image to at most 256 colours. Returns `None` if the result would be worse than quality 65.
pub fn quantize(pixels: Vec<RGBA8>, width: usize, height: usize) -> Result<Option<Quantized>> {
    let mut attributes = Attributes::new();
    attributes.set_quality(65, 85)?;
    attributes.set_speed(3)?;
    // a gamma of 0.0 means sRGB
    let mut image = attributes.new_image(pixels, width, height, 0.0)?;
    match attributes.quantize(&mut image) {
        Ok(mut result) => {
            result.set_dithering_level(1.0)?;
            let (palette, indices) = result.remapped(&mut image)?;
            Ok(Some(Quantized { palette, indices }))
        }
        Err(Error::QualityTooLow) => Ok(None),
        Err(error) => Err(error.into()),
    }
}
