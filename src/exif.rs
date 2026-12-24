//! Reads the orientation from an EXIF block, and builds a block that holds nothing else.
//!
//! An EXIF block is a TIFF file. It is stored as it is in a PNG `eXIf` chunk, and after `Exif\0\0` in a JPEG
//! `APP1` segment.

const ORIENTATION: u16 = 0x0112;
const SHORT: u16 = 3;

/// Returns the orientation, from 2 to 8. An orientation of 1 is the default, so it is `None`, as is a block that
/// does not parse.
pub fn orientation(tiff: &[u8]) -> Option<u8> {
    let big_endian = match tiff.get(..4)? {
        b"MM\0\x2a" => true,
        b"II\x2a\0" => false,
        _ => return None,
    };
    let short = |offset: usize| {
        let bytes = *tiff.get(offset..)?.first_chunk::<2>()?;
        Some(if big_endian { u16::from_be_bytes(bytes) } else { u16::from_le_bytes(bytes) })
    };
    let directory = *tiff.get(4..)?.first_chunk::<4>()?;
    let directory = if big_endian { u32::from_be_bytes(directory) } else { u32::from_le_bytes(directory) };
    let directory = usize::try_from(directory).ok()?;
    let entries = directory.checked_add(2)?;
    let count = usize::from(short(directory)?);
    let entry = (0..count)
        .map_while(|index| entries.checked_add(index * 12))
        .take_while(|entry| *entry < tiff.len())
        .find(|entry| short(*entry) == Some(ORIENTATION))?;
    // the value is stored in the entry itself, after its tag, type and count
    let value = if short(entry + 2)? == SHORT { short(entry + 8)? } else { return None };
    u8::try_from(value).ok().filter(|value| (2..=8).contains(value))
}

/// Builds an EXIF block whose only entry is the orientation.
pub fn only_orientation(orientation: u8) -> Vec<u8> {
    let mut tiff = b"MM\0\x2a\0\0\0\x08\0\x01".to_vec();
    tiff.extend(ORIENTATION.to_be_bytes());
    tiff.extend(SHORT.to_be_bytes());
    // one value, padded to 4 bytes, then the offset of the next directory, which is 0 for none
    tiff.extend([0, 0, 0, 1, 0, orientation, 0, 0, 0, 0, 0, 0]);
    tiff
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_images::exif_with_gps;

    #[test]
    fn round_trip() {
        for value in 2..=8 {
            assert_eq!(orientation(&only_orientation(value)), Some(value));
            assert_eq!(orientation(&exif_with_gps(value)), Some(value));
        }
        for value in [0, 1, 9] {
            assert_eq!(orientation(&exif_with_gps(value)), None);
        }
    }

    #[test]
    fn hostile_blocks_are_ignored() {
        let valid = exif_with_gps(6);
        for length in 0..18 {
            assert_eq!(orientation(&valid[..length]), None);
        }
        for offset in [u32::MAX, u32::MAX - 1, 1000] {
            let mut tiff = valid.clone();
            tiff[4..8].copy_from_slice(&offset.to_le_bytes());
            assert_eq!(orientation(&tiff), None);
        }
        let mut tiff = valid;
        tiff[8..10].copy_from_slice(&u16::MAX.to_le_bytes());
        tiff[10] = 0;
        assert_eq!(orientation(&tiff), None);
    }
}
