//! Compresses a JPEG by decoding it and encoding it again with mozjpeg at quality 75.
//!
//! mozjpeg reports errors by panicking, so [`crate::minify::minify`] calls this module inside `catch_unwind`.

use mozjpeg::{ColorSpace, Compress, Decompress, Marker};

use crate::error::{Error, Result};
use crate::exif;
use crate::tag::Segment;

const APP1: u8 = 0xE1;
const APP2: u8 = 0xE2;
const EXIF: &[u8] = b"Exif\0\0";
const ICC: &[u8] = b"ICC_PROFILE\0";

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
    encoder.set_quality(75.0);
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

fn orientation(segments: &[Segment]) -> Option<u8> {
    segments
        .iter()
        .filter(|segment| segment.kind == APP1)
        .find_map(|segment| segment.data.strip_prefix(EXIF))
        .and_then(exif::orientation)
}
