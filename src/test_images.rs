//! Generates and decodes small images for the tests. `tests/cli.rs` includes this file too.

use mozjpeg::{ColorSpace, Compress, Decompress};
use png::{BitDepth, ColorType};

/// A gradient with some deterministic noise, so that compression has detail to discard.
fn photo(width: usize, height: usize, pixel: impl Fn(u8, u8, u8) -> Vec<u8>) -> Vec<u8> {
    let mut noise = 1_u32;
    let mut out = Vec::new();
    for y in 0..height {
        for x in 0..width {
            noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let jitter = (noise >> 16) as u8 % 12;
            out.extend(pixel((x * 240 / width) as u8 + jitter, (y * 240 / height) as u8 + jitter, jitter));
        }
    }
    out
}

pub fn encode_png(width: usize, height: usize, color: ColorType, depth: BitDepth, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width as u32, height as u32);
    encoder.set_color(color);
    encoder.set_depth(depth);
    if color == ColorType::Indexed {
        encoder.set_palette([0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255].as_slice());
    }
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(data).unwrap();
    writer.finish().unwrap();
    out
}

pub fn photo_png(width: usize, height: usize) -> Vec<u8> {
    encode_png(width, height, ColorType::Rgb, BitDepth::Eight, &photo(width, height, |r, g, b| vec![r, g, b]))
}

pub fn transparent_png(width: usize, height: usize) -> Vec<u8> {
    // alpha goes from 0 at the left to 255 at the right
    let data = photo(width, height, |r, g, b| vec![200, g, b, r]);
    encode_png(width, height, ColorType::Rgba, BitDepth::Eight, &data)
}

pub fn grey_png(width: usize, height: usize) -> Vec<u8> {
    encode_png(width, height, ColorType::Grayscale, BitDepth::Eight, &photo(width, height, |r, _, _| vec![r]))
}

pub fn sixteen_bit_png(width: usize, height: usize) -> Vec<u8> {
    let data = photo(width, height, |r, g, b| vec![r, b, g, r, b, g]);
    encode_png(width, height, ColorType::Rgb, BitDepth::Sixteen, &data)
}

pub fn palette_png(width: usize, height: usize) -> Vec<u8> {
    encode_png(width, height, ColorType::Indexed, BitDepth::Eight, &photo(width, height, |r, _, _| vec![r % 4]))
}

pub fn animated_png(width: usize, height: usize) -> Vec<u8> {
    let data = photo(width, height, |r, g, b| vec![r, g, b]);
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width as u32, height as u32);
    encoder.set_color(ColorType::Rgb);
    encoder.set_animated(2, 0).unwrap();
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&data).unwrap();
    writer.write_image_data(&data).unwrap();
    writer.finish().unwrap();
    out
}

pub fn encode_jpeg(width: usize, height: usize, space: ColorSpace, quality: f32, data: &[u8]) -> Vec<u8> {
    let mut compress = Compress::new(space);
    compress.set_size(width, height);
    compress.set_quality(quality);
    let mut started = compress.start_compress(Vec::new()).unwrap();
    started.write_scanlines(data).unwrap();
    started.finish().unwrap()
}

pub fn photo_jpeg(width: usize, height: usize, quality: u8) -> Vec<u8> {
    let data = photo(width, height, |r, g, b| vec![r, g, b]);
    encode_jpeg(width, height, ColorSpace::JCS_RGB, f32::from(quality), &data)
}

pub fn grey_jpeg(width: usize, height: usize) -> Vec<u8> {
    encode_jpeg(width, height, ColorSpace::JCS_GRAYSCALE, 98.0, &photo(width, height, |r, _, _| vec![r]))
}

pub fn cmyk_jpeg(width: usize, height: usize) -> Vec<u8> {
    let data = photo(width, height, |r, g, b| vec![r, g, b, 0]);
    encode_jpeg(width, height, ColorSpace::JCS_CMYK, 98.0, &data)
}

/// Returns the width, height and RGBA pixels.
pub fn decode_png(bytes: &[u8]) -> (usize, usize, Vec<u8>) {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::ALPHA | png::Transformations::STRIP_16,
    );
    let mut reader = decoder.read_info().unwrap();
    let mut data = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut data).unwrap();
    let data = match info.color_type {
        ColorType::GrayscaleAlpha => data.as_chunks::<2>().0.iter().flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        _ => data,
    };
    (info.width as usize, info.height as usize, data)
}

/// Returns the width, height and RGB pixels.
pub fn decode_jpeg(bytes: &[u8]) -> (usize, usize, Vec<u8>) {
    let mut started = Decompress::new_mem(bytes).unwrap().rgb().unwrap();
    let data = started.read_scanlines::<u8>().unwrap();
    (started.width(), started.height(), data)
}

/// The largest mean difference of any channel, in levels out of 255.
pub fn mean_difference(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / a.len() as f64
}

/// Inserts a chunk directly after `IHDR`.
pub fn insert_png_chunk(png: &[u8], kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let body = [&kind, data].concat();
    let crc = body.iter().fold(u32::MAX, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| (crc >> 1) ^ (0xEDB8_8320 * (crc & 1)))
    });
    [&png[..33], &(data.len() as u32).to_be_bytes(), &body, &(!crc).to_be_bytes(), &png[33..]].concat()
}

/// Inserts a segment directly after the `APP0` segment that mozjpeg writes.
pub fn insert_jpeg_segment(jpeg: &[u8], marker: u8, data: &[u8]) -> Vec<u8> {
    assert_eq!(jpeg[3], 0xE0);
    let end = 4 + usize::from(u16::from_be_bytes([jpeg[4], jpeg[5]]));
    let length = (data.len() as u16 + 2).to_be_bytes();
    [&jpeg[..end], &[0xFF, marker], &length, data, &jpeg[end..]].concat()
}

/// A little-endian TIFF block with an orientation tag and a GPS position.
pub fn exif_with_gps(orientation: u8) -> Vec<u8> {
    let mut tiff = b"II\x2a\0\x08\0\0\0\x02\0".to_vec();
    tiff.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0, orientation, 0, 0, 0]);
    // the GPS directory is at offset 38, after this directory
    tiff.extend([0x25, 0x88, 4, 0, 1, 0, 0, 0, 38, 0, 0, 0]);
    tiff.extend([0, 0, 0, 0]);
    // GPSLatitudeRef = N
    tiff.extend([1, 0, 1, 0, 2, 0, 2, 0, 0, 0, b'N', 0, 0, 0, 0, 0, 0, 0]);
    tiff.extend(b"GPSMARKER");
    tiff
}
