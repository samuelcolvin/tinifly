//! Reads, writes and removes the tinimage tag, and parses the PNG chunks and JPEG segments that hold it.
//!
//! The tag is `tinimage:1 h=<hash>`, where the hash is XXH3-64 of the whole file without the tag. In a PNG it is a
//! `tEXt` chunk with the keyword `tinimage`, in a JPEG a `COM` segment.

use std::ops::Range;

use xxhash_rust::xxh3::Xxh3;

use crate::error::{Error, Result};

pub const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const PNG_KEYWORD: &[u8] = b"tinimage\0";
const JPEG_PREFIX: &[u8] = b"tinimage:";
/// The tag's version and the name of the hash field. A tag with any other start is ignored.
const VERSION: &str = "1 h=";

/// JPEG marker codes, the byte after `0xFF`.
pub const COM: u8 = 0xFE;
pub const APP0: u8 = 0xE0;
pub const APP15: u8 = 0xEF;
const SOS: u8 = 0xDA;
const EOI: u8 = 0xD9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
}

/// One PNG chunk, or one JPEG segment that has a length.
#[derive(Debug)]
pub struct Block<'a, Kind> {
    pub kind: Kind,
    /// Where the whole block is in the file, including its marker, length and CRC.
    pub range: Range<usize>,
    pub data: &'a [u8],
}

pub type Chunk<'a> = Block<'a, [u8; 4]>;
pub type Segment<'a> = Block<'a, u8>;

/// Returns the chunks of a PNG up to and including `IEND`. Bytes after `IEND` are allowed. CRCs are not checked.
pub fn png_chunks(bytes: &[u8]) -> Result<Vec<Chunk<'_>>> {
    let error = |problem| Error::Malformed { format: "PNG", problem };
    if !bytes.starts_with(PNG_SIGNATURE) {
        return Err(error("no signature"));
    }
    let mut chunks = Vec::new();
    let mut start = PNG_SIGNATURE.len();
    loop {
        let truncated = || error("the file is truncated");
        let (length, rest) = bytes[start..].split_first_chunk::<4>().ok_or_else(truncated)?;
        let (kind, rest) = rest.split_first_chunk::<4>().ok_or_else(truncated)?;
        let length = usize::try_from(u32::from_be_bytes(*length)).map_err(|_| truncated())?;
        // the data is followed by a 4 byte CRC
        let data = rest.get(..length).filter(|_| rest.len() - length >= 4).ok_or_else(truncated)?;
        let end = start + 12 + length;
        chunks.push(Chunk { kind: *kind, range: start..end, data });
        if chunks.len() == 1 && (kind != b"IHDR" || length != 13) {
            return Err(error("no IHDR chunk"));
        }
        if kind == b"IEND" {
            return Ok(chunks);
        }
        start = end;
    }
}

/// Returns the segments of a JPEG up to `EOI`, leaving out markers that have no length. Bytes after `EOI` are allowed.
///
/// The compressed data after each `SOS` is scanned for its end, because libjpeg fills in the missing part of a
/// truncated file with grey instead of returning an error.
pub fn jpeg_segments(bytes: &[u8]) -> Result<Vec<Segment<'_>>> {
    let error = |problem| Error::Malformed { format: "JPEG", problem };
    let truncated = || error("the file is truncated");
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return Err(error("no start of image"));
    }
    let mut segments = Vec::new();
    let mut start = 2;
    loop {
        if *bytes.get(start).ok_or_else(truncated)? != 0xFF {
            return Err(error("no marker where one should be"));
        }
        let kind = *bytes.get(start + 1).ok_or_else(truncated)?;
        match kind {
            // a marker may have any number of 0xFF bytes before it
            0xFF => start += 1,
            EOI => return Ok(segments),
            // TEM and RSTn have no length
            0x01 | 0xD0..=0xD7 => start += 2,
            0x00 | 0xD8 => return Err(error("unexpected marker")),
            _ => {
                let rest = &bytes[start + 2..];
                let length =
                    rest.first_chunk::<2>().map(|l| usize::from(u16::from_be_bytes(*l))).ok_or_else(truncated)?;
                if length < 2 {
                    return Err(error("segment length is less than 2"));
                }
                let data = rest.get(2..length).ok_or_else(truncated)?;
                let end = start + 2 + length;
                segments.push(Segment { kind, range: start..end, data });
                start = if kind == SOS { end + scan_length(&bytes[end..]).ok_or_else(truncated)? } else { end };
            }
        }
    }
}

/// Returns the length of the compressed data at the start of `bytes`, or `None` if no marker follows it.
///
/// `FF 00` is an escaped data byte and `FF D0` to `FF D7` are restart markers, so neither ends the data.
fn scan_length(bytes: &[u8]) -> Option<usize> {
    bytes.windows(2).position(|pair| pair[0] == 0xFF && !matches!(pair[1], 0x00 | 0xD0..=0xD7))
}

/// Whether the file has exactly one tag, of a known version, whose hash matches the rest of the file.
pub fn is_tagged(format: Format, bytes: &[u8]) -> Result<bool> {
    let tags = find(format, bytes)?;
    Ok(match tags.as_slice() {
        [(range, text)] => parse(text) == Some(hash(&[&bytes[..range.start], &bytes[range.end..]])),
        _ => false,
    })
}

/// Returns the file with a new tag, in place of any tags it had.
pub fn add(format: Format, bytes: &[u8]) -> Result<Vec<u8>> {
    let bytes = remove(format, bytes)?;
    let text = format!("{VERSION}{:016x}", hash(&[&bytes]));
    let (position, block) = match format {
        Format::Png => {
            let iend = png_chunks(&bytes)?.pop().map_or(bytes.len(), |chunk| chunk.range.start);
            (iend, png_chunk(*b"tEXt", &[PNG_KEYWORD, text.as_bytes()].concat()))
        }
        Format::Jpeg => {
            let segments = jpeg_segments(&bytes)?;
            // JFIF requires APP0 to be first, and EXIF readers look for APP1 directly after it
            let leading = segments.iter().take_while(|segment| (APP0..=APP15).contains(&segment.kind));
            let position = leading.last().map_or(2, |segment| segment.range.end);
            (position, jpeg_comment(&[JPEG_PREFIX, text.as_bytes()].concat()))
        }
    };
    Ok([&bytes[..position], &block, &bytes[position..]].concat())
}

/// Returns the file without its tags, including tags that are not valid.
fn remove(format: Format, bytes: &[u8]) -> Result<Vec<u8>> {
    let mut kept = Vec::with_capacity(bytes.len());
    let mut position = 0;
    for (range, _) in find(format, bytes)? {
        kept.extend_from_slice(&bytes[position..range.start]);
        position = range.end;
    }
    kept.extend_from_slice(&bytes[position..]);
    Ok(kept)
}

/// Finds every tag, valid or not. The text returned with each starts at the version.
fn find(format: Format, bytes: &[u8]) -> Result<Vec<(Range<usize>, &[u8])>> {
    Ok(match format {
        Format::Png => png_chunks(bytes)?
            .into_iter()
            .filter(|chunk| &chunk.kind == b"tEXt")
            .filter_map(|chunk| Some((chunk.range, chunk.data.strip_prefix(PNG_KEYWORD)?)))
            .collect(),
        Format::Jpeg => jpeg_segments(bytes)?
            .into_iter()
            .filter(|segment| segment.kind == COM)
            .filter_map(|segment| Some((segment.range, segment.data.strip_prefix(JPEG_PREFIX)?)))
            .collect(),
    })
}

/// Returns the hash in a tag's text, or `None` if the version is unknown or tinimage would not write that text.
fn parse(text: &[u8]) -> Option<u64> {
    let digits = str::from_utf8(text).ok()?.strip_prefix(VERSION)?;
    let valid = digits.len() == 16 && digits.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if valid { u64::from_str_radix(digits, 16).ok() } else { None }
}

fn hash(parts: &[&[u8]]) -> u64 {
    let mut hasher = Xxh3::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.digest()
}

/// Builds a PNG chunk. `data` must be short: it is one of the few chunks tinimage writes itself.
pub fn png_chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let body = [&kind, data].concat();
    let length = u32::try_from(data.len()).unwrap_or(u32::MAX);
    [&length.to_be_bytes(), body.as_slice(), &crc32(&body).to_be_bytes()].concat()
}

fn jpeg_comment(data: &[u8]) -> Vec<u8> {
    let length = u16::try_from(data.len() + 2).unwrap_or(u16::MAX);
    [&[0xFF, COM], &length.to_be_bytes(), data].concat()
}

/// The CRC-32 that PNG uses, one bit at a time, which is fast enough for the few bytes of a chunk tinimage writes.
fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| (crc >> 1) ^ (0xEDB8_8320 * (crc & 1)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_images as images;

    fn samples() -> [(Format, Vec<u8>); 2] {
        [(Format::Png, images::photo_png(40, 30)), (Format::Jpeg, images::photo_jpeg(40, 30, 95))]
    }

    fn pixels(format: Format, bytes: &[u8]) -> Vec<u8> {
        match format {
            Format::Png => images::decode_png(bytes).2,
            Format::Jpeg => images::decode_jpeg(bytes).2,
        }
    }

    #[test]
    fn crc_matches_the_specification() {
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
    }

    #[test]
    fn round_trip() {
        for (format, original) in samples() {
            assert!(!is_tagged(format, &original).unwrap());
            let tagged = add(format, &original).unwrap();
            assert!(is_tagged(format, &tagged).unwrap());
            assert_eq!(remove(format, &tagged).unwrap(), original);
            assert_eq!(pixels(format, &tagged), pixels(format, &original));
        }
    }

    #[test]
    fn exact_bytes_and_position() {
        for (format, original) in samples() {
            let tagged = add(format, &original).unwrap();
            let text = format!("1 h={:016x}", xxhash_rust::xxh3::xxh3_64(&original));
            match format {
                Format::Png => {
                    let chunks = png_chunks(&tagged).unwrap();
                    let [.., tag, end] = chunks.as_slice() else { panic!("too few chunks") };
                    assert_eq!((&tag.kind, &end.kind), (b"tEXt", b"IEND"));
                    assert_eq!(tag.data, format!("tinimage\0{text}").as_bytes());
                }
                Format::Jpeg => {
                    let segments = jpeg_segments(&tagged).unwrap();
                    assert_eq!((segments[0].kind, segments[1].kind), (APP0, COM));
                    assert_eq!(segments[1].data, format!("tinimage:{text}").as_bytes());
                }
            }
        }
    }

    #[test]
    fn any_changed_byte_makes_the_tag_invalid() {
        for (format, original) in samples() {
            let tagged = add(format, &original).unwrap();
            // covers pixels, metadata, the hash and the structure; a CRC of the tag's own chunk is the one exception
            let tag_crc = match format {
                Format::Png => find(format, &tagged).unwrap()[0].0.end - 4..tagged.len() - 12,
                Format::Jpeg => 0..0,
            };
            for index in (0..tagged.len()).filter(|index| !tag_crc.contains(index)) {
                let mut changed = tagged.clone();
                changed[index] ^= 1;
                assert!(!is_tagged(format, &changed).unwrap_or(false), "{format:?} byte {index}");
            }
        }
    }

    #[test]
    fn changed_metadata_makes_the_tag_invalid() {
        let tagged =
            add(Format::Png, &images::insert_png_chunk(&images::photo_png(8, 8), *b"tEXt", b"Author\0A")).unwrap();
        let position = tagged.windows(8).position(|w| w == b"Author\0A").unwrap();
        let mut changed = tagged.clone();
        changed[position + 7] = b'B';
        assert!(is_tagged(Format::Png, &tagged).unwrap());
        assert!(!is_tagged(Format::Png, &changed).unwrap());

        let tagged =
            add(Format::Jpeg, &images::insert_jpeg_segment(&images::photo_jpeg(8, 8, 90), COM, b"note A")).unwrap();
        let position = tagged.windows(6).position(|w| w == b"note A").unwrap();
        let mut changed = tagged.clone();
        changed[position + 5] = b'B';
        assert!(is_tagged(Format::Jpeg, &tagged).unwrap());
        assert!(!is_tagged(Format::Jpeg, &changed).unwrap());
    }

    #[test]
    fn tagging_twice_leaves_one_tag() {
        for (format, original) in samples() {
            let once = add(format, &original).unwrap();
            assert_eq!(add(format, &once).unwrap(), once);
            assert_eq!(find(format, &once).unwrap().len(), 1);
        }
    }

    #[test]
    fn unknown_or_invalid_tags_are_ignored_and_replaced() {
        for (format, original) in samples() {
            let hash = format!("{:016x}", hash(&[&original]));
            let upper = format!("1 h={}", hash.to_uppercase().replace(|c: char| c.is_ascii_digit(), "A"));
            for text in
                [format!("2 h={hash}"), format!("1 h={hash}0"), "1 h=+123456789abcdef".to_owned(), upper, String::new()]
            {
                let tagged = match format {
                    Format::Png => {
                        images::insert_png_chunk(&original, *b"tEXt", format!("tinimage\0{text}").as_bytes())
                    }
                    Format::Jpeg => images::insert_jpeg_segment(&original, COM, format!("tinimage:{text}").as_bytes()),
                };
                assert!(!is_tagged(format, &tagged).unwrap(), "{text}");
                assert_eq!(add(format, &tagged).unwrap(), add(format, &original).unwrap());
            }
        }
    }

    #[test]
    fn truncated_files_are_errors() {
        for (format, original) in samples() {
            let tagged = add(format, &original).unwrap();
            for length in 0..tagged.len() {
                assert!(is_tagged(format, &tagged[..length]).is_err(), "{format:?} cut to {length}");
                assert!(add(format, &tagged[..length]).is_err(), "{format:?} cut to {length}");
            }
        }
    }

    #[test]
    fn lengths_past_the_end_are_errors() {
        let mut png = images::photo_png(8, 8);
        png[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(png_chunks(&png).is_err());

        for length in [0_u16, 1, u16::MAX] {
            let mut jpeg = images::photo_jpeg(8, 8, 90);
            jpeg[4..6].copy_from_slice(&length.to_be_bytes());
            assert!(jpeg_segments(&jpeg).is_err());
        }
    }

    #[test]
    fn png_without_iend_is_an_error() {
        let png = images::photo_png(8, 8);
        assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
        assert!(png_chunks(&png[..png.len() - 12]).is_err());
    }

    #[test]
    fn fill_bytes_and_trailing_data_are_accepted() {
        let jpeg = images::photo_jpeg(8, 8, 90);
        let filled = [&jpeg[..2], &[0xFF, 0xFF], &jpeg[2..], b"trailing"].concat();
        assert_eq!(jpeg_segments(&filled).unwrap().len(), jpeg_segments(&jpeg).unwrap().len());
        assert!(is_tagged(Format::Jpeg, &add(Format::Jpeg, &filled).unwrap()).unwrap());
    }
}
