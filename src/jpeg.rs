//! Compresses a JPEG by decoding it and encoding it again with mozjpeg at quality 75.
//!
//! mozjpeg reports errors by panicking, so [`crate::minify::minify`] calls this module inside `catch_unwind`.

use mozjpeg::qtable::{MSSSIM_Chroma, MSSSIM_Luma};
use mozjpeg::{ColorSpace, Compress, Decompress, Marker};

use crate::error::{Error, Result};
use crate::exif;
use crate::tag::Segment;

const APP1: u8 = 0xE1;
const APP2: u8 = 0xE2;
const EXIF: &[u8] = b"Exif\0\0";
const ICC: &[u8] = b"ICC_PROFILE\0";

/// Used with mozjpeg's MS-SSIM quantization tables, which make files about 4% smaller than its default tables do at the
/// same SSIMULACRA2 score.
const QUALITY: f32 = 75.0;

/// The loss of colour detail, in levels out of 255, above which an image keeps its full colour resolution.
///
/// Halving the resolution makes files about 12% smaller at the same score for most images, but blurs small coloured
/// details such as text, and no quality setting makes up for that. In measurements, every image above this limit
/// scored at least 3 points higher with full resolution.
const MAX_CHROMA_LOSS: f32 = 1.5;

/// What the frame header (`SOF`) says about the image.
#[derive(Debug, Clone, Copy)]
pub struct Frame {
    pub precision: u8,
    pub components: u8,
}

pub fn frame(segments: &[Segment]) -> Result<Frame> {
    segments
        .iter()
        // C4, C8 and CC are in the same range but are not frame headers
        .find(|segment| matches!(segment.kind, 0xC0..=0xCF) && !matches!(segment.kind, 0xC4 | 0xC8 | 0xCC))
        .and_then(|segment| Some(Frame { precision: *segment.data.first()?, components: *segment.data.get(5)? }))
        .ok_or(Error::Malformed { format: "JPEG", problem: "no frame header" })
}

pub fn compress(bytes: &[u8], segments: &[Segment], frame: Frame) -> Result<Vec<u8>> {
    let decoder = Decompress::new_mem(bytes)?;
    let (space, mut decoder) = if frame.components == 1 {
        (ColorSpace::JCS_GRAYSCALE, decoder.grayscale()?)
    } else {
        (ColorSpace::JCS_RGB, decoder.rgb()?)
    };
    let pixels: Vec<u8> = decoder.read_scanlines()?;
    let (width, height) = (decoder.width(), decoder.height());
    decoder.finish()?;

    let mut encoder = Compress::new(space);
    encoder.set_size(width, height);
    encoder.set_quality(QUALITY);
    encoder.set_luma_qtable(&MSSSIM_Luma.scaled(QUALITY, QUALITY));
    encoder.set_chroma_qtable(&MSSSIM_Chroma.scaled(QUALITY, QUALITY));
    if space == ColorSpace::JCS_RGB && chroma_loss(&pixels, width) > MAX_CHROMA_LOSS {
        encoder.set_chroma_sampling_pixel_sizes((1, 1), (1, 1));
    }
    let mut encoder = encoder.start_compress(Vec::new())?;
    if let Some(orientation) = orientation(segments) {
        encoder.write_marker(Marker::APP(1), &[EXIF, &exif::only_orientation(orientation)].concat());
    }
    // mozjpeg's write_icc_profile numbers the segments from 0 instead of 1, so copy the originals
    for segment in segments.iter().filter(|segment| segment.kind == APP2 && segment.data.starts_with(ICC)) {
        encoder.write_marker(Marker::APP(2), segment.data);
    }
    encoder.write_scanlines(&pixels)?;
    Ok(encoder.finish()?)
}

/// Returns the root mean square error in Cb and Cr from replacing each block of 2 by 2 pixels with its average.
fn chroma_loss(pixels: &[u8], width: usize) -> f32 {
    let chroma = |pixel: &[u8; 3]| {
        let [r, g, b] = pixel.map(f32::from);
        [-0.1687 * r - 0.3313 * g + 0.5 * b, 0.5 * r - 0.4187 * g - 0.0813 * b]
    };
    let (rows, _) = pixels.as_chunks::<3>();
    // a sum for each pair of rows keeps f32 accurate, and the total of those needs f64
    let (mut total, mut count) = (0.0_f64, 0_u32);
    for pair in rows.chunks_exact(width * 2) {
        let (top, bottom) = pair.split_at(width);
        let mut sum = 0.0;
        for (top, bottom) in top.as_chunks::<2>().0.iter().zip(bottom.as_chunks::<2>().0) {
            let block = [&top[0], &top[1], &bottom[0], &bottom[1]].map(chroma);
            for channel in 0..2 {
                let values = block.map(|value| value[channel]);
                let mean = values.iter().sum::<f32>() / 4.0;
                sum += values.iter().map(|value| (value - mean).powi(2)).sum::<f32>();
            }
            count += 8;
        }
        total += f64::from(sum);
    }
    // the precision lost here is far below what matters for the comparison
    #[allow(clippy::cast_possible_truncation)]
    let mean = (total / f64::from(count.max(1))) as f32;
    mean.sqrt()
}

fn orientation(segments: &[Segment]) -> Option<u8> {
    segments
        .iter()
        .filter(|segment| segment.kind == APP1)
        .find_map(|segment| segment.data.strip_prefix(EXIF))
        .and_then(exif::orientation)
}
