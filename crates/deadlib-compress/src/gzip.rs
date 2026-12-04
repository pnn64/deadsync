//! Single-member gzip decoding.
use crate::{Error, checksum::crc32, zlib};

/// Decode the first gzip member, verifying its header, CRC and output size.
/// Return the output and the number of input bytes consumed.
pub fn decompress_prefix(input: &[u8], limit: usize) -> Result<(Vec<u8>, usize), Error> {
    let payload = header_len(input)?;
    let compressed = &input[payload..];
    let sized = compressed.last_chunk::<4>().map_or(0, |bytes| {
        let len = u32::from_le_bytes(*bytes) as usize;
        if len <= limit && len <= input.len().saturating_mul(128) && len <= 512 << 20 {
            len
        } else {
            0
        }
    });
    let (output, used) = zlib::decompress_raw_prefix(compressed, limit, sized)?;
    let footer = compressed[used..]
        .first_chunk::<8>()
        .ok_or(Error::Truncated)?;
    let (expected_crc, expected_len) = footer.split_at(4);
    if crc32(&output) != u32::from_le_bytes(expected_crc.try_into().unwrap())
        || output.len() as u32 != u32::from_le_bytes(expected_len.try_into().unwrap())
    {
        return Err(Error::Checksum);
    }
    Ok((output, payload + used + 8))
}

fn header_len(input: &[u8]) -> Result<usize, Error> {
    let header = input.first_chunk::<10>().ok_or(Error::Truncated)?;
    let flags = header[3];
    if header[..3] != [0x1f, 0x8b, 8] || flags & 0xe0 != 0 {
        return Err(Error::Invalid("gzip header"));
    }
    let mut rest = &input[10..];
    if flags & 4 != 0 {
        let (len, extra) = rest.split_first_chunk::<2>().ok_or(Error::Truncated)?;
        rest = extra
            .get(usize::from(u16::from_le_bytes(*len))..)
            .ok_or(Error::Truncated)?;
    }
    for bit in [8, 16] {
        if flags & bit != 0 {
            let Some(end) = rest.iter().take(65536).position(|&byte| byte == 0) else {
                return Err(if rest.len() >= 65536 {
                    Error::Invalid("gzip header field too long")
                } else {
                    Error::Truncated
                });
            };
            rest = &rest[end + 1..];
        }
    }
    if flags & 2 != 0 {
        let (crc, remainder) = rest.split_first_chunk::<2>().ok_or(Error::Truncated)?;
        if crc32(&input[..input.len() - rest.len()]) as u16 != u16::from_le_bytes(*crc) {
            return Err(Error::Checksum);
        }
        rest = remainder;
    }
    Ok(input.len() - rest.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn optional_header_fields_and_member_boundaries() {
        let payload = b"no dictionary or second gzip member\n";
        let mut deflater =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        deflater.write_all(payload).unwrap();
        let encoded = deflater.finish().unwrap();

        let mut gzip = vec![0x1f, 0x8b, 8, 0x1e, 0, 0, 0, 0, 0, 255];
        gzip.extend_from_slice(b"\x03\x00abcdata.bin\x00comment\x00");
        let header_end = gzip.len();
        gzip.extend_from_slice(&(crc32(&gzip) as u16).to_le_bytes());
        gzip.extend_from_slice(&encoded);
        gzip.extend_from_slice(&crc32(payload).to_le_bytes());
        gzip.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        let member_end = gzip.len();
        gzip.extend_from_slice(b"unused suffix");

        let mut reference = Vec::new();
        flate2::read::GzDecoder::new(gzip.as_slice())
            .read_to_end(&mut reference)
            .unwrap();
        assert_eq!(decompress_prefix(&gzip, 512), Ok((reference, member_end)));
        assert_eq!(
            decompress_prefix(&gzip, payload.len() - 1),
            Err(Error::LimitExceeded)
        );
        gzip[header_end] ^= 1;
        assert_eq!(decompress_prefix(&gzip, 512), Err(Error::Checksum));
    }
}
