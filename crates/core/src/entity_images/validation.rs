//! Decoding and structural validation of uploaded images.
//!
//! Size budget by construction: a max-size image (150 KB) base64-encodes to
//! 204,800 chars, so a serialized `entity_images` row stays under the relay's
//! per-event cap without a runtime branch.
//!
//! No image-decoding crate: a logo is checked by its PNG signature and IHDR, a
//! cover by a bounded walk of its JPEG segments.

use base64::engine::general_purpose::{STANDARD as BASE64_STANDARD, STANDARD_NO_PAD};
use base64::Engine as _;
use sha2::{Digest, Sha256};

use super::model::{
    EntityImageRole, MAX_COVER_HEIGHT, MAX_COVER_WIDTH, MAX_ENTITY_IMAGE_BYTES, MAX_LOGO_DIMENSION,
};
use crate::errors::{Error, Result, ValidationError};

/// Largest base64 input we bother decoding (`MAX_ENTITY_IMAGE_BYTES` encoded, plus padding).
const MAX_BASE64_LEN: usize = MAX_ENTITY_IMAGE_BYTES * 4 / 3 + 4;
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Result of a successful `decode_and_validate`.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedImage {
    pub bytes: Vec<u8>,
    pub sha256_hex: String,
    pub width: u32,
    pub height: u32,
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(ValidationError::InvalidInput(message.into()))
}

fn too_large() -> Error {
    invalid(format!(
        "Image exceeds the maximum size of {} KB",
        MAX_ENTITY_IMAGE_BYTES / 1024
    ))
}

/// Decodes base64 input and enforces the role's constraints.
///
/// Order: strip an optional `data:<mime>;base64,` prefix for the role's type;
/// reject oversized input before decoding; decode (STANDARD, falling back to
/// NO_PAD); check decoded size; check the format; sha256.
pub fn decode_and_validate(role: EntityImageRole, input: &str) -> Result<ValidatedImage> {
    let trimmed = input.trim();
    let prefix = format!("data:{};base64,", role.mime_type());
    let encoded = trimmed.strip_prefix(prefix.as_str()).unwrap_or(trimmed);
    if encoded.is_empty() {
        return Err(invalid("Image data is empty"));
    }
    if encoded.len() > MAX_BASE64_LEN {
        return Err(too_large());
    }

    let bytes = BASE64_STANDARD
        .decode(encoded)
        .or_else(|_| STANDARD_NO_PAD.decode(encoded))
        .map_err(|_| invalid("Image data is not valid base64"))?;
    if bytes.len() > MAX_ENTITY_IMAGE_BYTES {
        return Err(too_large());
    }

    let (width, height) = match role {
        EntityImageRole::Logo => png_dimensions(&bytes)?,
        EntityImageRole::Cover => jpeg_dimensions(&bytes)?,
    };

    Ok(ValidatedImage {
        sha256_hex: hex::encode(Sha256::digest(&bytes)),
        bytes,
        width,
        height,
    })
}

/// A logo: PNG signature, IHDR first, both sides in 1..=256.
fn png_dimensions(bytes: &[u8]) -> Result<(u32, u32)> {
    if bytes.len() < 24 || bytes[..8] != PNG_SIGNATURE {
        return Err(invalid("Logo image must be a PNG"));
    }
    if &bytes[12..16] != b"IHDR" {
        return Err(invalid("Logo PNG is missing its IHDR chunk"));
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    let range = 1..=MAX_LOGO_DIMENSION;
    if !range.contains(&width) || !range.contains(&height) {
        return Err(invalid(format!(
            "Logo dimensions {width}x{height} must be between 1 and {MAX_LOGO_DIMENSION} pixels"
        )));
    }
    Ok((width, height))
}

/// A cover: a JPEG whose segments are walked with length checks. Only
/// baseline (SOF0) and progressive (SOF2) frames are accepted, the frame must
/// come before the first scan, its sides must be within 1400x580, and the
/// file must end its image with EOI. Every step moves forward, so the walk
/// is linear in the input, which is at most 150 KB.
fn jpeg_dimensions(bytes: &[u8]) -> Result<(u32, u32)> {
    let malformed = || invalid("Cover image is not a valid JPEG");
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return Err(invalid("Cover image must be a JPEG"));
    }

    let mut pos = 2;
    let mut frame: Option<(u32, u32)> = None;
    let mut scanned = false;
    loop {
        // Marker: one or more 0xFF fill bytes, then the marker code.
        if pos >= bytes.len() || bytes[pos] != 0xFF {
            return Err(malformed());
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        let Some(&marker) = bytes.get(pos) else {
            return Err(malformed());
        };
        pos += 1;

        match marker {
            // EOI ends the image only after at least one scan.
            0xD9 => {
                return frame.filter(|_| scanned).ok_or_else(malformed);
            }
            // Markers with no length: TEM and restart markers.
            0x01 | 0xD0..=0xD7 => continue,
            0x00 | 0xD8 => return Err(malformed()),
            _ => {}
        }

        let Some(length_bytes) = bytes.get(pos..pos + 2) else {
            return Err(malformed());
        };
        let length = usize::from(u16::from_be_bytes([length_bytes[0], length_bytes[1]]));
        if length < 2 || pos + length > bytes.len() {
            return Err(malformed());
        }
        let segment = &bytes[pos + 2..pos + length];
        pos += length;

        match marker {
            0xC0 | 0xC2 => {
                // Six bytes, then three for each component (at least one).
                if frame.is_some()
                    || segment.len() < 9
                    || segment.len() != 6 + 3 * usize::from(segment[5])
                {
                    return Err(malformed());
                }
                let height = u32::from(u16::from_be_bytes([segment[1], segment[2]]));
                let width = u32::from(u16::from_be_bytes([segment[3], segment[4]]));
                if width == 0 || height == 0 || width > MAX_COVER_WIDTH || height > MAX_COVER_HEIGHT
                {
                    return Err(invalid(format!(
                        "Cover dimensions {width}x{height} must be between 1x1 and {MAX_COVER_WIDTH}x{MAX_COVER_HEIGHT} pixels"
                    )));
                }
                frame = Some((width, height));
            }
            // Every other start-of-frame: lossless, hierarchical, arithmetic.
            0xC1 | 0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                return Err(invalid(
                    "Cover JPEG must be baseline or progressive (SOF0 or SOF2)",
                ));
            }
            0xDA => {
                // Four bytes plus two for each component (at least one).
                if frame.is_none()
                    || segment.len() < 6
                    || segment.len() != 4 + 2 * usize::from(segment[0])
                {
                    return Err(malformed());
                }
                scanned = true;
                let mut has_data = false;
                // Entropy-coded data runs to the next marker that is not a
                // stuffed zero or a restart marker.
                loop {
                    let Some(offset) = bytes[pos..].iter().position(|&b| b == 0xFF) else {
                        return Err(malformed());
                    };
                    has_data |= offset > 0;
                    pos += offset;
                    match bytes.get(pos + 1) {
                        None => return Err(malformed()),
                        Some(0x00) => {
                            has_data = true;
                            pos += 2;
                        }
                        Some(0xD0..=0xD7) => pos += 2,
                        Some(0xFF) => pos += 1,
                        Some(_) => break,
                    }
                }
                // Fill bytes and restart markers alone are not image data.
                if !has_data {
                    return Err(malformed());
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1x1 RGBA PNG (70 bytes).
    const ONE_PX_PNG_BASE64: &str =
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
    const ONE_PX_PNG_SHA256: &str =
        "497790947d4666760ce38f3c00e852c71fdb66cae849bae8e9ede352719e1581";
    /// Chromium's `canvas.toBlob(..., "image/jpeg", 0.85)` of a 700x290 canvas.
    const BROWSER_JPEG: &[u8] = include_bytes!("fixtures/browser-cover-700x290.jpg");
    /// A progressive (SOF2) JPEG, 1400x580.
    const PROGRESSIVE_JPEG: &[u8] = include_bytes!("fixtures/progressive-1400x580.jpg");

    fn logo(input: &str) -> Result<ValidatedImage> {
        decode_and_validate(EntityImageRole::Logo, input)
    }

    fn cover(bytes: &[u8]) -> Result<ValidatedImage> {
        decode_and_validate(EntityImageRole::Cover, &BASE64_STANDARD.encode(bytes))
    }

    fn png_header(width: u32, height: u32, total_len: usize) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(total_len.max(24));
        bytes.extend_from_slice(&PNG_SIGNATURE);
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.resize(total_len.max(24), 0);
        bytes
    }

    fn segment(marker: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, marker];
        out.extend_from_slice(&u16::try_from(body.len() + 2).unwrap().to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    fn sof(marker: u8, width: u16, height: u16) -> Vec<u8> {
        let mut body = vec![8];
        body.extend_from_slice(&height.to_be_bytes());
        body.extend_from_slice(&width.to_be_bytes());
        body.extend_from_slice(&[1, 1, 0x11, 0]);
        segment(marker, &body)
    }

    /// SOI, APP0, a frame, one scan with stuffed and restart bytes, EOI.
    fn jpeg(frame: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8];
        out.extend(segment(0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0"));
        out.extend(segment(0xDB, &[0; 65]));
        out.extend_from_slice(frame);
        out.extend(segment(0xC4, &[0; 20]));
        out.extend(segment(0xDA, &[1, 1, 0, 0, 0x3F, 0]));
        out.extend_from_slice(&[0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD3, 0x56]);
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    }

    fn error_message(err: Error) -> String {
        match err {
            Error::Validation(ValidationError::InvalidInput(msg)) => msg,
            other => panic!("expected InvalidInput, got {other:?}"),
        }
    }

    #[test]
    fn accepts_valid_one_pixel_png_and_hashes_it() {
        let validated = logo(ONE_PX_PNG_BASE64).expect("valid png");
        assert_eq!((validated.width, validated.height), (1, 1));
        assert_eq!(validated.bytes.len(), 70);
        assert_eq!(validated.sha256_hex, ONE_PX_PNG_SHA256);
    }

    #[test]
    fn strips_data_uri_prefix_and_accepts_unpadded_base64() {
        let with_prefix = format!("data:image/png;base64,{ONE_PX_PNG_BASE64}");
        assert_eq!(logo(&with_prefix).unwrap().sha256_hex, ONE_PX_PNG_SHA256);
        let unpadded = ONE_PX_PNG_BASE64.trim_end_matches('=');
        assert_eq!(logo(unpadded).unwrap().sha256_hex, ONE_PX_PNG_SHA256);
    }

    #[test]
    fn rejects_oversized_encoded_input_before_decoding() {
        // Not valid base64 at all: reaching the decoder would give the base64 message.
        let input = "!".repeat(MAX_BASE64_LEN + 1);
        let msg = error_message(logo(&input).unwrap_err());
        assert!(msg.contains("maximum size"), "{msg}");
    }

    #[test]
    fn rejects_empty_and_invalid_base64() {
        assert!(error_message(logo("   ").unwrap_err()).contains("empty"));
        assert!(error_message(logo("not*base64*at*all").unwrap_err()).contains("not valid base64"));
    }

    #[test]
    fn rejects_non_png_logos_and_missing_ihdr() {
        let mut bytes = png_header(1, 1, 64);
        bytes[1] = b'X';
        let msg = error_message(logo(&BASE64_STANDARD.encode(&bytes)).unwrap_err());
        assert!(msg.contains("must be a PNG"), "{msg}");

        let msg = error_message(
            decode_and_validate(EntityImageRole::Logo, &BASE64_STANDARD.encode(BROWSER_JPEG))
                .unwrap_err(),
        );
        assert!(msg.contains("must be a PNG"), "{msg}");

        let mut bytes = png_header(1, 1, 64);
        bytes[12..16].copy_from_slice(b"IDAT");
        let msg = error_message(logo(&BASE64_STANDARD.encode(&bytes)).unwrap_err());
        assert!(msg.contains("IHDR"), "{msg}");
    }

    #[test]
    fn rejects_zero_and_oversized_logo_dimensions() {
        for (w, h) in [(0, 1), (1, 0), (257, 1), (1, 257)] {
            let msg =
                error_message(logo(&BASE64_STANDARD.encode(png_header(w, h, 64))).unwrap_err());
            assert!(msg.contains("dimensions"), "{w}x{h}: {msg}");
        }
        let ok = logo(&BASE64_STANDARD.encode(png_header(256, 256, 64))).unwrap();
        assert_eq!((ok.width, ok.height), (256, 256));
    }

    #[test]
    fn rejects_decoded_bytes_over_limit() {
        let bytes = png_header(1, 1, MAX_ENTITY_IMAGE_BYTES + 1);
        let msg = error_message(logo(&BASE64_STANDARD.encode(&bytes)).unwrap_err());
        assert!(msg.contains("maximum size"), "{msg}");
        logo(&BASE64_STANDARD.encode(png_header(1, 1, MAX_ENTITY_IMAGE_BYTES)))
            .expect("exactly 150 KB accepted");
    }

    #[test]
    fn accepts_browser_and_progressive_jpeg_covers() {
        let browser = cover(BROWSER_JPEG).expect("browser output");
        assert_eq!((browser.width, browser.height), (700, 290));
        let with_prefix = format!(
            "data:image/jpeg;base64,{}",
            BASE64_STANDARD.encode(BROWSER_JPEG)
        );
        decode_and_validate(EntityImageRole::Cover, &with_prefix).expect("data uri");

        let progressive = cover(PROGRESSIVE_JPEG).expect("progressive");
        assert_eq!((progressive.width, progressive.height), (1400, 580));

        let built = cover(&jpeg(&sof(0xC0, 1400, 580))).expect("baseline at the limit");
        assert_eq!((built.width, built.height), (1400, 580));
        cover(&jpeg(&sof(0xC2, 1, 1))).expect("progressive 1x1");

        // Scan data that starts with a stuffed 0xFF is valid.
        let mut stuffed = vec![0xFF, 0xD8];
        stuffed.extend(sof(0xC0, 10, 10));
        stuffed.extend(segment(0xDA, &[1, 1, 0, 0, 0x3F, 0]));
        stuffed.extend_from_slice(&[0xFF, 0x00, 0x12, 0xFF, 0xD9]);
        cover(&stuffed).expect("scan data starting with a stuffed byte");
    }

    #[test]
    fn rejects_png_and_non_jpeg_covers() {
        let png = BASE64_STANDARD.decode(ONE_PX_PNG_BASE64).unwrap();
        assert!(error_message(cover(&png).unwrap_err()).contains("must be a JPEG"));
        assert!(error_message(cover(b"GIF89a").unwrap_err()).contains("must be a JPEG"));
    }

    #[test]
    fn rejects_zero_and_oversized_cover_dimensions() {
        for (w, h) in [(0, 10), (10, 0), (1401, 580), (1400, 581)] {
            let msg = error_message(cover(&jpeg(&sof(0xC0, w, h))).unwrap_err());
            assert!(msg.contains("dimensions"), "{w}x{h}: {msg}");
        }
    }

    #[test]
    fn rejects_unsupported_frame_types() {
        for marker in [0xC1, 0xC3, 0xC5, 0xC9, 0xCF] {
            let msg = error_message(cover(&jpeg(&sof(marker, 10, 10))).unwrap_err());
            assert!(
                msg.contains("baseline or progressive"),
                "{marker:#x}: {msg}"
            );
        }
    }

    #[test]
    fn rejects_malformed_markers_and_lengths() {
        let good = jpeg(&sof(0xC0, 10, 10));
        let not_valid = |bytes: &[u8]| {
            let msg = error_message(cover(bytes).unwrap_err());
            assert!(msg.contains("not a valid JPEG"), "{msg}");
        };

        // A segment that does not start with 0xFF.
        let mut bytes = good.clone();
        bytes[2] = 0x00;
        not_valid(&bytes);

        // A segment length below two, and one running past the end.
        let mut bytes = good.clone();
        bytes[4..6].copy_from_slice(&[0, 1]);
        not_valid(&bytes);
        let mut bytes = good.clone();
        bytes[4..6].copy_from_slice(&[0xFF, 0xF0]);
        not_valid(&bytes);

        // A second SOI, and an escaped zero where a marker should be.
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xD8];
        bytes.extend_from_slice(&good[2..]);
        not_valid(&bytes);
        not_valid(&[0xFF, 0xD8, 0xFF, 0x00, 0xFF, 0xD9]);

        // A scan before any frame, and two frames.
        let mut bytes = vec![0xFF, 0xD8];
        bytes.extend(segment(0xDA, &[1, 1, 0, 0, 0x3F, 0]));
        bytes.extend_from_slice(&[0x12, 0xFF, 0xD9]);
        not_valid(&bytes);
        let mut frames = sof(0xC0, 10, 10);
        frames.extend(sof(0xC0, 10, 10));
        not_valid(&jpeg(&frames));

        // A frame segment too short to hold its dimensions.
        not_valid(&jpeg(&segment(0xC0, &[8, 0, 10])));

        // A frame with no components, and one with fewer than it declares.
        not_valid(&jpeg(&segment(0xC0, &[8, 0, 10, 0, 10, 0])));
        not_valid(&jpeg(&segment(0xC0, &[8, 0, 10, 0, 10, 3, 1, 0x11, 0])));

        // EOI with no frame at all, and EOI right after a frame with no scan.
        not_valid(&[0xFF, 0xD8, 0xFF, 0xD9]);
        let mut bytes = vec![0xFF, 0xD8];
        bytes.extend(sof(0xC0, 10, 10));
        bytes.extend_from_slice(&[0xFF, 0xD9]);
        not_valid(&bytes);

        // A scan whose header is empty, names no component or names more than
        // it holds, and a scan with no data before EOI.
        let empty_header = jpeg(&sof(0xC0, 10, 10));
        let sos = empty_header
            .windows(2)
            .position(|w| w == [0xFF, 0xDA])
            .unwrap();
        for header in [&[][..], &[0, 0, 0, 0, 0x3F, 0], &[2, 1, 0, 0, 0x3F, 0]] {
            let mut bytes = empty_header[..sos].to_vec();
            bytes.extend(segment(0xDA, header));
            bytes.extend_from_slice(&[0x12, 0xFF, 0xD9]);
            not_valid(&bytes);
        }
        for scan in [&[][..], &[0xFF], &[0xFF, 0xD0]] {
            let mut bytes = empty_header[..sos].to_vec();
            bytes.extend(segment(0xDA, &[1, 1, 0, 0, 0x3F, 0]));
            bytes.extend_from_slice(scan);
            bytes.extend_from_slice(&[0xFF, 0xD9]);
            not_valid(&bytes);
        }
    }

    #[test]
    fn rejects_truncated_jpegs() {
        for source in [
            jpeg(&sof(0xC0, 10, 10)),
            BROWSER_JPEG.to_vec(),
            PROGRESSIVE_JPEG.to_vec(),
        ] {
            // Every proper prefix fails: no EOI, a cut segment or a cut scan.
            for len in [
                3,
                4,
                5,
                6,
                20,
                source.len() / 2,
                source.len() - 2,
                source.len() - 1,
            ] {
                assert!(cover(&source[..len]).is_err(), "prefix of {len} accepted");
            }
        }
    }
}
