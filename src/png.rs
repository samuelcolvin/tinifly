//! Compresses a PNG: reduces it to a palette of 256 colours if the quality allows, then optimizes it with oxipng.

use std::io::Cursor;

use oxipng::{BitDepth, Options, RawImage, StripChunks, indexset};
use png::{ColorType, Decoder, Transformations};
use rgb::RGBA8;

use crate::error::{Error, Result};
use crate::exif;
use crate::quantize::{Quantized, quantize};
use crate::tag::{Chunk, PNG_SIGNATURE, png_chunk};

/// Chunks that change how the image looks. `eXIf` is kept too, reduced to the orientation.
const COLOUR_CHUNKS: [[u8; 4]; 4] = [*b"iCCP", *b"sRGB", *b"gAMA", *b"cHRM"];

/// The most that deflate can compress: 258 bytes in 2 bits.
const MAX_DEFLATE_RATIO: usize = 1032;

struct Decoded {
    width: u32,
    height: u32,
    pixels: Vec<RGBA8>,
    /// Whether the ICC profile is for greyscale. The specification does not allow one in a PNG with a palette.
    grey_profile: bool,
}

pub fn compress(bytes: &[u8], chunks: &[Chunk]) -> Result<Vec<u8>> {
    let Decoded { width, height, pixels, grey_profile } = decode(bytes, chunks)?;
    let has_profile = chunks.iter().any(|chunk| &chunk.kind == b"iCCP");
    let metadata: Vec<([u8; 4], Vec<u8>)> = chunks
        .iter()
        // a decoder must ignore sRGB when there is a profile, but oxipng would drop the profile
        .filter(|chunk| COLOUR_CHUNKS.contains(&chunk.kind) && !(has_profile && &chunk.kind == b"sRGB"))
        .map(|chunk| (chunk.kind, chunk.data.to_vec()))
        .chain(orientation(chunks).map(|value| (*b"eXIf", exif::only_orientation(value))))
        .collect();

    let mut options = Options::from_preset(4);
    options.strip = StripChunks::Keep(indexset! {*b"iCCP", *b"sRGB", *b"gAMA", *b"cHRM", *b"eXIf"});
    options.color_type_reduction = !grey_profile;

    let quantized = if grey_profile { None } else { quantize(pixels, width as usize, height as usize)? };
    Ok(match quantized {
        Some(Quantized { palette, indices }) => {
            let color = oxipng::ColorType::Indexed { palette };
            let mut image = RawImage::new(width, height, color, BitDepth::Eight, indices)?;
            for (kind, data) in metadata {
                image.add_png_chunk(kind, data);
            }
            image.create_optimized_png(&options)?
        }
        None => oxipng::optimize_from_memory(&with_metadata(bytes, chunks, &metadata), &options)?,
    })
}

fn orientation(chunks: &[Chunk]) -> Option<u8> {
    chunks.iter().find(|chunk| &chunk.kind == b"eXIf").and_then(|chunk| exif::orientation(chunk.data))
}

/// Rebuilds the file from the chunks that hold the image and `metadata`, leaving out all other chunks.
fn with_metadata(bytes: &[u8], chunks: &[Chunk], metadata: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = PNG_SIGNATURE.to_vec();
    for chunk in chunks {
        if matches!(&chunk.kind, b"IHDR" | b"PLTE" | b"tRNS" | b"IDAT" | b"IEND") {
            out.extend_from_slice(&bytes[chunk.range.clone()]);
        }
        if &chunk.kind == b"IHDR" {
            // all of these have to be before PLTE and IDAT
            out.extend(metadata.iter().flat_map(|(kind, data)| png_chunk(*kind, data)));
        }
    }
    out
}

fn decode(bytes: &[u8], chunks: &[Chunk]) -> Result<Decoded> {
    let mut decoder = Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(Transformations::EXPAND | Transformations::ALPHA | Transformations::STRIP_16);
    let mut reader = decoder.read_info()?;
    let grey_profile = reader.info().icc_profile.as_ref().is_some_and(|icc| icc.get(16..20) == Some(b"GRAY"));

    // the header can claim any size, so compare it with the data before allocating memory for it
    let compressed: usize = chunks.iter().filter(|chunk| &chunk.kind == b"IDAT").map(|chunk| chunk.data.len()).sum();
    let possible =
        |size: &usize| reader.info().raw_bytes() <= compressed.saturating_mul(MAX_DEFLATE_RATIO) && *size > 0;
    let size = reader.output_buffer_size().filter(possible);
    let size = size.ok_or(Error::Malformed { format: "PNG", problem: "too little data for the image size" })?;

    let mut data = vec![0; size];
    let info = reader.next_frame(&mut data)?;
    let pixels = match info.color_type {
        ColorType::GrayscaleAlpha => {
            data.as_chunks::<2>().0.iter().map(|p| RGBA8::new(p[0], p[0], p[0], p[1])).collect()
        }
        // the transformations expand every other type to RGBA
        _ => data.as_chunks::<4>().0.iter().map(|p| RGBA8::new(p[0], p[1], p[2], p[3])).collect(),
    };
    Ok(Decoded { width: info.width, height: info.height, pixels, grey_profile })
}
