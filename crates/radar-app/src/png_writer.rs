//! Pure-Rust PNG encoder (zero external image/compression crates).
//!
//! Writes spec-compliant 8-bit RGBA PNG files using uncompressed DEFLATE stored blocks
//! inside a valid zlib wrapper (with exact CRC-32 chunk checksums and Adler-32 stream checksum).

use std::fs;
use std::path::Path;

/// Standard 8-byte PNG file signature.
pub const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

/// Maximum payload per DEFLATE stored block (RFC 1951).
const MAX_STORED_BLOCK: usize = 65_535;

/// Encode a raw RGBA8 buffer (`width * height * 4` bytes) into a complete PNG byte stream.
pub fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("PNG dimensions must be non-zero".to_string());
    }
    let expected_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "PNG dimensions overflow usize".to_string())?;
    if rgba.len() != expected_len {
        return Err(format!(
            "RGBA buffer length mismatch: expected {expected_len} bytes for {width}x{height}, got {}",
            rgba.len()
        ));
    }

    let row_bytes = (width as usize) * 4;
    let raw_len = (row_bytes + 1) * (height as usize);
    let mut filtered = Vec::with_capacity(raw_len);
    for row in rgba.chunks_exact(row_bytes) {
        filtered.push(0u8); // Filter type 0 (None)
        filtered.extend_from_slice(row);
    }

    let zlib_stream = wrap_zlib_stored(&filtered);

    let mut out = Vec::with_capacity(PNG_SIGNATURE.len() + 25 + zlib_stream.len() + 24);
    out.extend_from_slice(&PNG_SIGNATURE);

    // IHDR: width(4), height(4), bit_depth(1)=8, color_type(1)=6 (RGBA),
    // compression(1)=0, filter(1)=0, interlace(1)=0.
    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8;
    ihdr[9] = 6;
    ihdr[10] = 0;
    ihdr[11] = 0;
    ihdr[12] = 0;
    write_chunk(&mut out, *b"IHDR", &ihdr);

    // IDAT: zlib-wrapped uncompressed DEFLATE stored blocks.
    write_chunk(&mut out, *b"IDAT", &zlib_stream);

    // IEND: empty end-of-image chunk.
    write_chunk(&mut out, *b"IEND", &[]);

    Ok(out)
}

/// Encode an [`egui::ColorImage`] to PNG bytes.
///
/// When `force_opaque` is true, alpha is clamped to `255` so opaque OpenGL framebuffer
/// captures never suffer from driver-dependent alpha channel quirks.
#[allow(dead_code)]
pub fn encode_color_image_png(image: &egui::ColorImage, force_opaque: bool) -> Result<Vec<u8>, String> {
    let width = u32::try_from(image.size[0]).map_err(|_| "screenshot width exceeds u32")?;
    let height = u32::try_from(image.size[1]).map_err(|_| "screenshot height exceeds u32")?;

    if !force_opaque && image.pixels.iter().all(|px| px.a() == 255) {
        let mut rgba = Vec::with_capacity(image.pixels.len() * 4);
        for px in &image.pixels {
            rgba.extend_from_slice(&px.to_array());
        }
        return encode_rgba_png(width, height, &rgba);
    }

    let mut rgba = Vec::with_capacity(image.pixels.len() * 4);
    for px in &image.pixels {
        rgba.push(px.r());
        rgba.push(px.g());
        rgba.push(px.b());
        rgba.push(if force_opaque { 255 } else { px.a() });
    }
    encode_rgba_png(width, height, &rgba)
}

/// Encode an [`egui::ColorImage`] and write it to `path` (creating parent directories if needed).
#[allow(dead_code)]
pub fn write_color_image_png(
    path: &Path,
    image: &egui::ColorImage,
    force_opaque: bool,
) -> Result<(), String> {
    let png_bytes = encode_color_image_png(image, force_opaque)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "failed to create screenshot directory '{}': {e}",
                    parent.display()
                )
            })?;
        }
    }
    fs::write(path, png_bytes)
        .map_err(|e| format!("failed to write PNG to '{}': {e}", path.display()))
}

/// Wrap raw bytes in a valid zlib stream composed of uncompressed DEFLATE stored blocks.
fn wrap_zlib_stored(raw: &[u8]) -> Vec<u8> {
    let num_blocks = raw.len().div_ceil(MAX_STORED_BLOCK).max(1);
    let mut out = Vec::with_capacity(2 + raw.len() + num_blocks * 5 + 4);

    // Zlib header: CMF = 0x78 (Deflate, 32 KiB window), FLG = 0x01 (no dict, fastest, check bits valid).
    // (0x78 * 256 + 0x01) = 30721 = 31 * 991.
    out.push(0x78);
    out.push(0x01);

    if raw.is_empty() {
        out.push(0x01); // BFINAL=1, BTYPE=00
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(!0u16).to_le_bytes());
    } else {
        let mut offset = 0usize;
        while offset < raw.len() {
            let remaining = raw.len() - offset;
            let block_len = remaining.min(MAX_STORED_BLOCK);
            let is_final = offset + block_len == raw.len();

            out.push(if is_final { 0x01 } else { 0x00 });
            let len_u16 = block_len as u16;
            let nlen_u16 = !len_u16;
            out.extend_from_slice(&len_u16.to_le_bytes());
            out.extend_from_slice(&nlen_u16.to_le_bytes());
            out.extend_from_slice(&raw[offset..offset + block_len]);
            offset += block_len;
        }
    }

    let adler = adler32(raw);
    out.extend_from_slice(&adler.to_be_bytes());
    out
}

fn write_chunk(out: &mut Vec<u8>, chunk_type: [u8; 4], data: &[u8]) {
    let len = u32::try_from(data.len()).expect("PNG chunk length fits in u32");
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&chunk_type);
    out.extend_from_slice(data);
    let crc = crc32_two(&chunk_type, data);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Compute standard PNG/IEEE 802.3 CRC-32 over two contiguous slices (`chunk_type || data`).
pub fn crc32_two(a: &[u8], b: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in a.iter().chain(b.iter()) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Compute RFC 1950 Adler-32 checksum.
pub fn adler32(data: &[u8]) -> u32 {
    const MOD_ADLER: u32 = 65_521;
    let mut s1: u32 = 1;
    let mut s2: u32 = 0;

    // Process in chunks of 5552 bytes to avoid overflow before modulo.
    for chunk in data.chunks(5_552) {
        for &b in chunk {
            s1 += u32::from(b);
            s2 += s1;
        }
        s1 %= MOD_ADLER;
        s2 %= MOD_ADLER;
    }

    (s2 << 16) | s1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icon::{generate_radar_icon_rgba, TRAY_ICON_SIZE};

    /// Parse PNG chunks and verify signature, chunk CRCs, IHDR dimensions, and DEFLATE/Adler-32 integrity.
    fn verify_png_structure(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        assert!(bytes.len() > 8);
        assert_eq!(&bytes[0..8], &PNG_SIGNATURE, "invalid PNG signature");

        let mut pos = 8usize;
        let mut width = 0u32;
        let mut height = 0u32;
        let mut saw_ihdr = false;
        let mut saw_iend = false;
        let mut idat = Vec::new();

        while pos < bytes.len() {
            let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
            let chunk_type: [u8; 4] = bytes[pos + 4..pos + 8].try_into().unwrap();
            let data = &bytes[pos + 8..pos + 8 + len];
            let stored_crc =
                u32::from_be_bytes(bytes[pos + 8 + len..pos + 12 + len].try_into().unwrap());
            let computed_crc = crc32_two(&chunk_type, data);
            assert_eq!(
                stored_crc,
                computed_crc,
                "CRC mismatch for chunk {:?}",
                std::str::from_utf8(&chunk_type)
            );

            match &chunk_type {
                b"IHDR" => {
                    assert_eq!(len, 13);
                    width = u32::from_be_bytes(data[0..4].try_into().unwrap());
                    height = u32::from_be_bytes(data[4..8].try_into().unwrap());
                    assert_eq!(data[8], 8); // 8-bit depth
                    assert_eq!(data[9], 6); // RGBA color type
                    saw_ihdr = true;
                }
                b"IDAT" => idat.extend_from_slice(data),
                b"IEND" => {
                    assert_eq!(len, 0);
                    saw_iend = true;
                }
                _ => {}
            }
            pos += 12 + len;
        }

        assert!(saw_ihdr, "missing IHDR chunk");
        assert!(saw_iend, "missing IEND chunk");
        assert!(!idat.is_empty(), "missing IDAT chunk");

        // Verify zlib header check & unpack stored DEFLATE blocks.
        let header = u16::from_be_bytes([idat[0], idat[1]]);
        assert_eq!(header % 31, 0, "invalid zlib header checksum");

        let mut zpos = 2usize;
        let mut raw = Vec::new();
        loop {
            let bhead = idat[zpos];
            zpos += 1;
            assert_eq!(bhead & 0b110, 0, "expected stored block (BTYPE=00)");
            let len = u16::from_le_bytes([idat[zpos], idat[zpos + 1]]);
            let nlen = u16::from_le_bytes([idat[zpos + 2], idat[zpos + 3]]);
            assert_eq!(len, !nlen, "DEFLATE LEN/NLEN mismatch");
            zpos += 4;
            raw.extend_from_slice(&idat[zpos..zpos + len as usize]);
            zpos += len as usize;
            if (bhead & 1) != 0 {
                break;
            }
        }
        let stored_adler = u32::from_be_bytes(idat[zpos..zpos + 4].try_into().unwrap());
        assert_eq!(stored_adler, adler32(&raw), "Adler-32 mismatch");
        assert_eq!(zpos + 4, idat.len());

        // Strip scanline filter bytes and recover RGBA pixels.
        let stride = (width as usize) * 4 + 1;
        assert_eq!(raw.len(), stride * (height as usize));
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for row in raw.chunks_exact(stride) {
            assert_eq!(row[0], 0);
            pixels.extend_from_slice(&row[1..]);
        }

        (width, height, pixels)
    }

    #[test]
    fn checksum_known_vectors() {
        assert_eq!(crc32_two(b"123456789", b""), 0xCBF4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn encodes_and_roundtrips_small_and_multiblock_pngs() {
        // Small 32x32 procedural radar icon.
        let icon = generate_radar_icon_rgba(TRAY_ICON_SIZE);
        let png = encode_rgba_png(TRAY_ICON_SIZE, TRAY_ICON_SIZE, &icon).expect("encode icon png");
        let (w, h, decoded) = verify_png_structure(&png);
        assert_eq!((w, h), (TRAY_ICON_SIZE, TRAY_ICON_SIZE));
        assert_eq!(decoded, icon);

        // Multi-block image (> 65,535 bytes raw): 200x120 RGBA = 96,120 bytes filtered.
        let width = 200u32;
        let height = 120u32;
        let mut big = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                big.push((x & 0xFF) as u8);
                big.push((y & 0xFF) as u8);
                big.push(((x ^ y) & 0xFF) as u8);
                big.push(255);
            }
        }
        let big_png = encode_rgba_png(width, height, &big).expect("encode multi-block png");
        let (bw, bh, bdec) = verify_png_structure(&big_png);
        assert_eq!((bw, bh), (width, height));
        assert_eq!(bdec, big);
    }

    #[test]
    fn rejects_invalid_dimensions_or_buffer_size() {
        assert!(encode_rgba_png(0, 10, &[]).is_err());
        assert!(encode_rgba_png(4, 4, &[0u8; 12]).is_err());
    }

    #[test]
    fn writes_color_image_png_with_opaque_and_alpha_modes() {
        let pixels = vec![
            egui::Color32::from_rgba_unmultiplied(13, 16, 23, 128),
            egui::Color32::from_rgba_unmultiplied(56, 189, 248, 255),
            egui::Color32::from_rgba_unmultiplied(16, 185, 129, 200),
            egui::Color32::from_rgba_unmultiplied(244, 63, 94, 0),
        ];
        let image = egui::ColorImage::new([2, 2], pixels);

        let opaque_png = encode_color_image_png(&image, true).expect("encode opaque");
        let (w, h, opaque_pixels) = verify_png_structure(&opaque_png);
        assert_eq!((w, h), (2, 2));
        for px in opaque_pixels.as_chunks::<4>().0 {
            assert_eq!(px[3], 255, "force_opaque must emit alpha=255");
        }

        let tmp_dir = std::env::temp_dir().join(format!("radar-png-test-{}", std::process::id()));
        let tmp_file = tmp_dir.join("nested").join("shot.png");
        write_color_image_png(&tmp_file, &image, true).expect("write png to disk");
        let on_disk = fs::read(&tmp_file).expect("read written png");
        let (dw, dh, _) = verify_png_structure(&on_disk);
        assert_eq!((dw, dh), (2, 2));

        let _ = fs::remove_file(&tmp_file);
        let _ = fs::remove_dir(tmp_dir.join("nested"));
        let _ = fs::remove_dir(&tmp_dir);
    }
}
