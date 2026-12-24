//! Decides whether an image is already minified, and compresses it if not. A normal run and `--check` both use this.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::error::{Error, Result};
use crate::tag::{self, Format, PNG_SIGNATURE};
use crate::{jpeg, png};

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    AlreadyMinified,
    /// The new contents of the file, including the tag.
    Minified(Vec<u8>),
    /// The file is an image that minifly does not support. Holds what it is, such as `WebP data`.
    Unsupported(&'static str),
}

/// Compresses the contents of an image file.
///
/// The image libraries can panic, and mozjpeg does for every error, so a panic is returned as an error.
pub fn minify(bytes: &[u8]) -> Result<Outcome> {
    catch_unwind(AssertUnwindSafe(|| match bytes {
        _ if bytes.starts_with(PNG_SIGNATURE) => minify_png(bytes),
        _ if bytes.starts_with(b"\xFF\xD8\xFF") => minify_jpeg(bytes),
        _ => other_format(bytes).map(Outcome::Unsupported).ok_or(Error::UnknownFormat),
    }))
    .unwrap_or_else(|payload| Err(Error::Panic(panic_message(payload.as_ref()))))
}

fn minify_png(bytes: &[u8]) -> Result<Outcome> {
    let chunks = tag::png_chunks(bytes)?;
    // the colour type is byte 9 of IHDR, and 3 is a palette
    let has_palette = chunks.first().and_then(|ihdr| ihdr.data.get(9)) == Some(&3);
    if tag::is_tagged(Format::Png, bytes)? || has_palette {
        Ok(Outcome::AlreadyMinified)
    } else if chunks.iter().any(|chunk| &chunk.kind == b"acTL") {
        Ok(Outcome::Unsupported("animated PNG"))
    } else {
        finish(Format::Png, bytes, &png::compress(bytes, &chunks)?)
    }
}

fn minify_jpeg(bytes: &[u8]) -> Result<Outcome> {
    let segments = tag::jpeg_segments(bytes)?;
    if tag::is_tagged(Format::Jpeg, bytes)? {
        return Ok(Outcome::AlreadyMinified);
    }
    let frame = jpeg::frame(&segments)?;
    if frame.precision != 8 {
        Ok(Outcome::Unsupported("JPEG that is not 8 bit"))
    } else if frame.components == 4 {
        Ok(Outcome::Unsupported("CMYK JPEG"))
    } else {
        finish(Format::Jpeg, bytes, &jpeg::compress(bytes, &segments, frame)?)
    }
}

/// Adds the tag, unless the tagged file would be less than 5% smaller than the original.
fn finish(format: Format, original: &[u8], compressed: &[u8]) -> Result<Outcome> {
    let tagged = tag::add(format, compressed)?;
    Ok(if tagged.len() * 100 > original.len() * 95 { Outcome::AlreadyMinified } else { Outcome::Minified(tagged) })
}

/// Names other image formats, which are sometimes saved with a `.png` or `.jpg` extension.
fn other_format(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("WebP data"),
        [b'G', b'I', b'F', b'8', ..] => Some("GIF data"),
        [_, _, _, _, b'f', b't', b'y', b'p', b'a', b'v', b'i', b'f' | b's', ..] => Some("AVIF data"),
        [_, _, _, _, b'f', b't', b'y', b'p', b'h' | b'm', b'e' | b'i', ..] => Some("HEIF data"),
        [b'B', b'M', _, _, _, _, 0, 0, 0, 0, ..] => Some("BMP data"),
        [b'I', b'I', 0x2A, 0, ..] | [b'M', b'M', 0, 0x2A, ..] => Some("TIFF data"),
        _ => None,
    }
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    let text = payload.downcast_ref::<String>().map(String::as_str).or_else(|| payload.downcast_ref::<&str>().copied());
    text.unwrap_or("an image library panicked").to_owned()
}

#[cfg(test)]
mod tests {
    use ::png::{BitDepth, ColorType};

    use super::*;
    use crate::exif;
    use crate::tag::{jpeg_segments, png_chunks};
    use crate::test_images as images;

    /// Minifies an image that has to be compressible, and checks that a second run does nothing.
    fn minified(bytes: &[u8]) -> Vec<u8> {
        match minify(bytes).unwrap() {
            Outcome::Minified(result) => {
                assert!(result.len() * 100 <= bytes.len() * 95);
                assert_eq!(minify(&result).unwrap(), Outcome::AlreadyMinified);
                result
            }
            other => panic!("not minified: {other:?}"),
        }
    }

    fn icc_profile(space: [u8; 4], length: usize) -> Vec<u8> {
        let mut profile = vec![0; length];
        profile[..4].copy_from_slice(&u32::try_from(length).unwrap().to_be_bytes());
        profile[12..16].copy_from_slice(b"mntr");
        profile[16..20].copy_from_slice(&space);
        profile[36..40].copy_from_slice(b"acsp");
        profile
    }

    /// The data of an `iCCP` chunk, with the profile in one stored deflate block.
    fn iccp(profile: &[u8]) -> Vec<u8> {
        let length = u16::try_from(profile.len()).unwrap();
        let (a, b) = profile
            .iter()
            .fold((1_u32, 0), |(a, b), byte| ((a + u32::from(*byte)) % 65521, (a + b + u32::from(*byte)) % 65521));
        let adler = (b << 16 | a).to_be_bytes();
        [b"test\0\0\x78\x01\x01", &length.to_le_bytes()[..], &(!length).to_le_bytes(), profile, &adler].concat()
    }

    fn chunk(png: &[u8], kind: [u8; 4]) -> Option<&[u8]> {
        png_chunks(png).unwrap().into_iter().find(|chunk| chunk.kind == kind).map(|chunk| chunk.data)
    }

    #[test]
    fn png_gets_a_palette_and_looks_the_same() {
        let original = images::photo_png(120, 90);
        let result = minified(&original);
        assert_eq!(chunk(&result, *b"IHDR").unwrap()[9], 3);
        let (before, after) = (images::decode_png(&original), images::decode_png(&result));
        assert_eq!((before.0, before.1), (after.0, after.1));
        assert!(images::mean_difference(&before.2, &after.2) < 8.0);
    }

    #[test]
    fn jpeg_is_progressive_and_looks_the_same() {
        let original = images::photo_jpeg(120, 90, 98);
        let result = minified(&original);
        // SOF2 is a progressive frame
        assert!(jpeg_segments(&result).unwrap().iter().any(|segment| segment.kind == 0xC2));
        let (before, after) = (images::decode_jpeg(&original), images::decode_jpeg(&result));
        assert_eq!((before.0, before.1), (after.0, after.1));
        assert!(images::mean_difference(&before.2, &after.2) < 8.0);
    }

    #[test]
    fn a_small_gradient_in_a_flat_image_stays_smooth() {
        // imagequant's own choice for this image is far fewer colours, which shows as bands
        let pixel = |x: u8, y: usize| if y < 20 { [x, 40, 255 - x] } else { [30, 30, 30] };
        let data: Vec<u8> = (0..400).flat_map(|y| (0..=255).flat_map(move |x| pixel(x, y))).collect();
        let result = minified(&images::insert_png_chunk(
            &images::encode_png(256, 400, ColorType::Rgb, BitDepth::Eight, &data),
            *b"tEXt",
            &[b'x'; 9000],
        ));
        let colours = chunk(&result, *b"PLTE").unwrap().len() / 3;
        assert!((60..=64).contains(&colours), "{colours} colours");
    }

    #[test]
    fn jpeg_keeps_full_colour_resolution_only_for_colour_detail() {
        // byte 7 of the frame header is the sampling of the first component, and 0x22 halves the resolution of the others
        let sampling = |jpeg: &[u8]| {
            let segments = jpeg_segments(jpeg).unwrap();
            segments.iter().find(|segment| segment.kind == 0xC2).unwrap().data[7]
        };
        assert_eq!(sampling(&minified(&images::photo_jpeg(120, 90, 98))), 0x22);

        // thin red and blue lines
        let data: Vec<u8> =
            (0..120 * 90).flat_map(|i| if i % 5 == 0 { [220, 30, 30] } else { [30, 30, 200] }).collect();
        // encode without halving the colour resolution, so that the lines are still there to detect
        let mut encoder = ::mozjpeg::Compress::new(::mozjpeg::ColorSpace::JCS_RGB);
        encoder.set_size(120, 90);
        encoder.set_quality(98.0);
        encoder.set_chroma_sampling_pixel_sizes((1, 1), (1, 1));
        let mut encoder = encoder.start_compress(Vec::new()).unwrap();
        encoder.write_scanlines(&data).unwrap();
        assert_eq!(sampling(&minified(&encoder.finish().unwrap())), 0x11);
    }

    #[test]
    fn transparency_survives() {
        let original = images::transparent_png(120, 90);
        let (before, after) = (images::decode_png(&original).2, images::decode_png(&minified(&original)).2);
        let alpha = |pixels: &[u8]| pixels.iter().skip(3).step_by(4).copied().collect::<Vec<_>>();
        let (before, after) = (alpha(&before), alpha(&after));
        assert!(before.iter().any(|a| (100..150).contains(a)));
        assert!(images::mean_difference(&before, &after) < 8.0);
        assert!(before.iter().zip(&after).all(|(before, after)| before.abs_diff(*after) < 60));
    }

    #[test]
    fn grey_png_stays_grey() {
        let original = images::grey_png(120, 90);
        let (before, after) = (images::decode_png(&original).2, images::decode_png(&minified(&original)).2);
        assert!(after.as_chunks::<4>().0.iter().all(|p| p[0] == p[1] && p[1] == p[2] && p[3] == 255));
        assert!(images::mean_difference(&before, &after) < 5.0);
    }

    #[test]
    fn grey_with_alpha_png_works() {
        let data: Vec<u8> = images::decode_png(&images::transparent_png(120, 90)).2;
        let data: Vec<u8> = data.as_chunks::<4>().0.iter().flat_map(|p| [p[1], p[3]]).collect();
        let original = images::encode_png(120, 90, ColorType::GrayscaleAlpha, BitDepth::Eight, &data);
        let (before, after) = (images::decode_png(&original).2, images::decode_png(&minified(&original)).2);
        assert!(after.as_chunks::<4>().0.iter().all(|p| p[0] == p[1] && p[1] == p[2]));
        assert!(images::mean_difference(&before, &after) < 8.0);
    }

    #[test]
    fn grey_jpeg_stays_grey() {
        let result = minified(&images::grey_jpeg(120, 90));
        assert_eq!(jpeg::frame(&jpeg_segments(&result).unwrap()).unwrap().components, 1);
    }

    #[test]
    fn sixteen_bit_png_works() {
        let original = images::sixteen_bit_png(120, 90);
        let result = minified(&original);
        assert!(images::mean_difference(&images::decode_png(&original).2, &images::decode_png(&result).2) < 8.0);
    }

    #[test]
    fn noise_that_cannot_be_quantized_is_kept_exactly() {
        // every pixel has a different colour, spread over the whole colour cube; repeating rows leave something to gain
        let row: Vec<u8> =
            (0..4096_u32).flat_map(|i| [i * 37 % 256, i * 101 % 251, i / 16].map(|v| v.to_le_bytes()[0])).collect();
        let original = images::encode_png(4096, 8, ColorType::Rgb, BitDepth::Eight, &row.repeat(8));
        // add metadata, so that the lossless result is more than 5% smaller
        let original =
            images::insert_png_chunk(&original, *b"tEXt", &[b"Comment\0".as_slice(), &[b'x'; 9000]].concat());
        let result = minified(&original);
        assert_ne!(chunk(&result, *b"IHDR").unwrap()[9], 3);
        assert_eq!(images::decode_png(&original).2, images::decode_png(&result).2);
        assert_eq!(png_chunks(&result).unwrap().iter().filter(|chunk| &chunk.kind == b"tEXt").count(), 1);
    }

    #[test]
    fn jpeg_orientation_survives_without_gps() {
        let exif = [b"Exif\0\0".as_slice(), &images::exif_with_gps(6)].concat();
        let original = images::insert_jpeg_segment(&images::photo_jpeg(120, 90, 98), 0xE1, &exif);
        let result = minified(&original);
        let segments = jpeg_segments(&result).unwrap();
        let blocks: Vec<_> = segments.iter().filter_map(|segment| segment.data.strip_prefix(b"Exif\0\0")).collect();
        assert_eq!(blocks, [exif::only_orientation(6)]);
        assert!(!result.windows(9).any(|w| w == b"GPSMARKER"));
        assert_eq!(segments.iter().take(3).map(|s| s.kind).collect::<Vec<_>>(), [0xE0, 0xE1, 0xFE]);
    }

    #[test]
    fn png_colour_chunks_and_orientation_survive_without_gps() {
        let mut original = images::insert_png_chunk(&images::photo_png(120, 90), *b"eXIf", &images::exif_with_gps(6));
        original = images::insert_png_chunk(&original, *b"gAMA", &45455_u32.to_be_bytes());
        original = images::insert_png_chunk(&original, *b"cHRM", &[1; 32]);
        original = images::insert_png_chunk(&original, *b"tIME", &[7, 234, 12, 24, 0, 0, 0]);
        original = images::insert_png_chunk(&original, *b"sRGB", &[0]);
        let result = minified(&original);
        assert_eq!(chunk(&result, *b"eXIf").unwrap(), exif::only_orientation(6));
        assert_eq!(chunk(&result, *b"gAMA").unwrap(), 45455_u32.to_be_bytes());
        assert_eq!(chunk(&result, *b"cHRM").unwrap(), [1; 32]);
        assert_eq!(chunk(&result, *b"sRGB").unwrap(), [0]);
        assert_eq!(chunk(&result, *b"tIME"), None);
        assert!(!result.windows(9).any(|w| w == b"GPSMARKER"));
    }

    #[test]
    fn png_icc_profile_survives() {
        let profile = |png: &[u8]| {
            let reader = ::png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
            reader.info().icc_profile.as_ref().map(|icc| icc.to_vec())
        };
        let rgb = icc_profile(*b"RGB ", 500);
        let result = minified(&images::insert_png_chunk(&images::photo_png(120, 90), *b"iCCP", &iccp(&rgb)));
        assert_eq!(profile(&result), Some(rgb));

        // a greyscale profile is not allowed with a palette, so this image is only compressed losslessly
        let grey = icc_profile(*b"GRAY", 500);
        let original = images::insert_png_chunk(&images::grey_png(120, 90), *b"tEXt", &[b'x'; 5000]);
        let result = minified(&images::insert_png_chunk(&original, *b"iCCP", &iccp(&grey)));
        assert_eq!(profile(&result), Some(grey));
        assert_eq!(chunk(&result, *b"IHDR").unwrap()[9], 0);
        assert_eq!(images::decode_png(&original).2, images::decode_png(&result).2);
    }

    #[test]
    fn jpeg_icc_profile_in_two_segments_survives() {
        let profile = icc_profile(*b"RGB ", 90_000);
        let parts: Vec<Vec<u8>> = profile
            .chunks(60_000)
            .zip(1_u8..)
            .map(|(part, number)| [b"ICC_PROFILE\0", &[number, 2][..], part].concat())
            .collect();
        // each is inserted directly after APP0, so add the last first
        let original = images::insert_jpeg_segment(&images::photo_jpeg(1000, 800, 98), 0xE2, &parts[1]);
        let original = images::insert_jpeg_segment(&original, 0xE2, &parts[0]);
        let result = minified(&original);
        let segments = jpeg_segments(&result).unwrap();
        let after: Vec<_> =
            segments.iter().filter(|segment| segment.kind == 0xE2).map(|segment| segment.data).collect();
        assert_eq!(after, parts);
    }

    #[test]
    fn unsupported_images() {
        let webp = b"RIFF\x24\0\0\0WEBPVP8 ";
        assert_eq!(minify(webp).unwrap(), Outcome::Unsupported("WebP data"));
        assert_eq!(minify(&images::animated_png(60, 60)).unwrap(), Outcome::Unsupported("animated PNG"));
        assert_eq!(minify(&images::cmyk_jpeg(60, 60)).unwrap(), Outcome::Unsupported("CMYK JPEG"));
        let mut twelve_bit = images::photo_jpeg(60, 60, 90);
        let sof = jpeg_segments(&twelve_bit).unwrap().iter().find(|s| s.kind == 0xC2).unwrap().range.start;
        twelve_bit[sof + 4] = 12;
        assert_eq!(minify(&twelve_bit).unwrap(), Outcome::Unsupported("JPEG that is not 8 bit"));
    }

    #[test]
    fn already_minified_images() {
        assert_eq!(minify(&images::palette_png(60, 60)).unwrap(), Outcome::AlreadyMinified);
        // the palette and the tag take more space than this image's one pixel
        assert_eq!(minify(&images::photo_png(1, 1)).unwrap(), Outcome::AlreadyMinified);
        assert_eq!(minify(&images::photo_jpeg(120, 90, 60)).unwrap(), Outcome::AlreadyMinified);
    }

    #[test]
    fn an_edited_image_is_minified_again() {
        let result = minified(&images::photo_jpeg(120, 90, 98));
        let tag = jpeg_segments(&result).unwrap().into_iter().find(|s| s.kind == tag::COM).unwrap().data.to_vec();
        // an editor that saves a new image and keeps the comment
        let edited = images::insert_jpeg_segment(&images::photo_jpeg(130, 90, 98), tag::COM, &tag);
        let result = minified(&edited);
        assert_eq!(jpeg_segments(&result).unwrap().iter().filter(|s| s.kind == tag::COM).count(), 1);
    }

    #[test]
    fn hostile_input_is_an_error() {
        let mut huge = images::photo_png(8, 8);
        huge[16..24].copy_from_slice(&[0, 1, 0x86, 0xA0, 0, 1, 0x86, 0xA0]);
        let crc = ::png::Decoder::new(std::io::Cursor::new(&huge)).read_info().is_err();
        assert!(crc, "the header's CRC is wrong");
        for bytes in [b"".as_slice(), b"garbage", b"\x89PNG\r\n\x1a\n", b"\xFF\xD8\xFF", b"\xFF\xD8\xFF\xD9", &huge] {
            assert!(minify(bytes).is_err());
        }
    }

    #[test]
    fn a_png_header_with_an_impossible_size_is_an_error() {
        let png = images::photo_png(8, 8);
        let mut header = png[16..29].to_vec();
        header[..8].copy_from_slice(&[0, 1, 0x86, 0xA0, 0, 1, 0x86, 0xA0]);
        let png = [&png[..8], &tag::png_chunk(*b"IHDR", &header), &png[33..]].concat();
        let error = minify(&png).unwrap_err().to_string();
        assert_eq!(error, "invalid PNG: too little data for the image size");
    }

    #[test]
    fn corrupt_images_never_panic() {
        for original in [images::photo_png(20, 20), images::photo_jpeg(20, 20, 95)] {
            for index in 0..original.len() {
                let mut corrupt = original.clone();
                corrupt[index] ^= 0xFF;
                // some changes still decode, so only the absence of a panic is checked
                let _ = minify(&corrupt);
                assert!(minify(&original[..index]).is_err());
            }
        }
    }
}
