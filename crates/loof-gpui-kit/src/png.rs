//! Minimal PNG encoder, with no dependency: an 8-bit RGB or RGBA image, "stored" deflate blocks (no
//! compression). It serves the window capture by rereading its own swap chain
//! ([`crate::presentation::capture_png`]) and the rasterized SVG images ([`crate::svg_image`]):
//! bulky files, but fifty lines of code that can be reread at a glance.

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    for (index, slot) in table.iter_mut().enumerate() {
        let mut value = index as u32;
        for _ in 0..8 {
            value = if value & 1 == 1 {
                0xedb8_8320 ^ (value >> 1)
            } else {
                value >> 1
            };
        }
        *slot = value;
    }
    table
}

/// CRC-32 (IEEE), that of the PNG chunks.
pub fn crc32(table: &[u32; 256], bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for byte in bytes {
        crc = table[((crc ^ u32::from(*byte)) & 0xff) as usize] ^ (crc >> 8);
    }
    crc ^ 0xffff_ffff
}

/// Adler-32 checksum of the zlib stream.
pub fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for byte in bytes {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn chunk(out: &mut Vec<u8>, table: &[u32; 256], kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut body = Vec::with_capacity(4 + data.len());
    body.extend_from_slice(kind);
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(table, &body).to_be_bytes());
}

/// Encodes `rgb` (`width × height × 3` bytes, row by row) as PNG.
pub fn encode_rgb(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
    assert_eq!(rgb.len(), width as usize * height as usize * 3, "RGB size");
    encode(width, height, rgb, 3, 2)
}

/// Encodes `rgba` (`width × height × 4` bytes, row by row, **non-premultiplied** alpha) as PNG.
pub fn encode_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    assert_eq!(
        rgba.len(),
        width as usize * height as usize * 4,
        "RGBA size"
    );
    encode(width, height, rgba, 4, 6)
}

/// `channels` bytes per pixel, PNG `color_type` (2: RGB, 6: RGBA).
fn encode(width: u32, height: u32, pixels: &[u8], channels: usize, color_type: u8) -> Vec<u8> {
    let table = crc_table();
    let stride = width as usize * channels;
    let mut raw = Vec::with_capacity((stride + 1) * height as usize);
    for row in pixels.chunks_exact(stride.max(1)).take(height as usize) {
        raw.push(0); // filter "None"
        raw.extend_from_slice(row);
    }
    // zlib stream: header, stored blocks of 65,535 bytes at most, Adler-32.
    let mut zlib = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65_535).peekable();
    if blocks.peek().is_none() {
        zlib.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(block) = blocks.next() {
        zlib.push(u8::from(blocks.peek().is_none()));
        zlib.extend_from_slice(&(block.len() as u16).to_le_bytes());
        zlib.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    // 8 bits, RGB or RGBA, deflate, filter 0, no interlacing.
    header.extend_from_slice(&[8, color_type, 0, 0, 0]);
    let mut out = SIGNATURE.to_vec();
    chunk(&mut out, &table, b"IHDR", &header);
    chunk(&mut out, &table, b"IDAT", &zlib);
    chunk(&mut out, &table, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checksums_match_their_reference_values() {
        assert_eq!(crc32(&crc_table(), b"123456789"), 0xcbf4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
    }

    #[test]
    fn a_png_has_its_signature_chunks_and_a_valid_stream() {
        let rgb: Vec<u8> = (0..(4 * 3 * 3)).map(|value| value as u8).collect();
        let png = encode_rgb(4, 3, &rgb);
        assert_eq!(&png[..8], &SIGNATURE);
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(&png[16..20], &4u32.to_be_bytes());
        assert_eq!(&png[20..24], &3u32.to_be_bytes());
        assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
        // The IDAT keeps the pixels as is, preceded by each row's filter.
        let needle: Vec<u8> = std::iter::once(0)
            .chain(rgb[..12].iter().copied())
            .collect();
        assert!(png.windows(needle.len()).any(|window| window == needle));
    }

    #[test]
    fn an_rgba_png_declares_its_alpha_channel() {
        let rgba = vec![9u8; 2 * 2 * 4];
        let png = encode_rgba(2, 2, &rgba);
        // IHDR: width, height, depth 8, color type 6 (RGBA).
        assert_eq!(&png[24..26], &[8, 6]);
        let needle = [0u8, 9, 9, 9, 9, 9, 9, 9, 9];
        assert!(png.windows(needle.len()).any(|window| window == needle));
    }

    #[test]
    fn an_image_larger_than_one_stored_block_is_split_in_blocks() {
        let rgb = vec![7u8; 200 * 120 * 3];
        let png = encode_rgb(200, 120, &rgb);
        // 72,120 bytes of filtered rows: one full block of 65,535 bytes, then the rest.
        assert!(png.len() > 72_120);
        let full_block_header = [0u8, 0xff, 0xff, 0x00, 0x00];
        assert!(png.windows(5).any(|window| window == full_block_header));
    }
}
