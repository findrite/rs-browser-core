//! Response body decompression based on Content-Encoding header.

use std::io::Read;

use crate::net::error::NetError;

/// Decompress a response body based on the Content-Encoding value.
///
/// The output is capped at [`crate::net::limits::max_body_bytes`].
pub fn decompress(body: &[u8], encoding: &str) -> Result<Vec<u8>, NetError> {
    decompress_capped(body, encoding, crate::net::limits::max_body_bytes())
}

/// Decompress with an explicit output cap in bytes.
pub fn decompress_capped(body: &[u8], encoding: &str, cap: usize) -> Result<Vec<u8>, NetError> {
    match encoding {
        "gzip" => decompress_gzip(body, cap),
        "deflate" => decompress_deflate(body, cap),
        "br" => decompress_brotli(body, cap),
        "zstd" => decompress_zstd(body, cap),
        "" | "identity" => Ok(body.to_vec()),
        other => Err(NetError::Http(format!("unsupported encoding: {other}"))),
    }
}

/// Read at most `cap` bytes from `reader`; one byte more is an error.
fn read_capped<R: Read>(reader: R, cap: usize, out: &mut Vec<u8>) -> std::io::Result<()> {
    let limit = (cap as u64).saturating_add(1);
    reader.take(limit).read_to_end(out)?;
    if out.len() > cap {
        return Err(std::io::Error::other(format!(
            "decompressed body too large: more than {cap} bytes"
        )));
    }
    Ok(())
}

fn decompress_gzip(body: &[u8], cap: usize) -> Result<Vec<u8>, NetError> {
    let decoder = flate2::read::GzDecoder::new(body);
    let mut out = Vec::new();
    read_capped(decoder, cap, &mut out)
        .map_err(|e| NetError::Http(format!("gzip decompression failed: {e}")))?;
    Ok(out)
}

fn decompress_deflate(body: &[u8], cap: usize) -> Result<Vec<u8>, NetError> {
    let decoder = flate2::read::DeflateDecoder::new(body);
    let mut out = Vec::new();
    read_capped(decoder, cap, &mut out)
        .map_err(|e| NetError::Http(format!("deflate decompression failed: {e}")))?;
    Ok(out)
}

fn decompress_brotli(body: &[u8], cap: usize) -> Result<Vec<u8>, NetError> {
    let decoder = brotli::Decompressor::new(body, 4096);
    let mut out = Vec::new();
    match read_capped(decoder, cap, &mut out) {
        Ok(()) => Ok(out),
        Err(e) if out.len() > cap => {
            Err(NetError::Http(format!("brotli decompression failed: {e}")))
        }
        Err(e) => {
            // Fallback: some servers (yandex, a few CDNs) advertise Content-Encoding: br
            // in headers but actually send identity body when the body is already small
            // or when an intermediary strips the encoding. If the body looks like HTML/text
            // or is empty, return it as-is instead of failing the whole request.
            if body.is_empty() {
                return Ok(Vec::new());
            }
            let looks_like_text = body
                .iter()
                .take(32)
                .all(|b| b.is_ascii_graphic() || b.is_ascii_whitespace());
            if looks_like_text {
                return Ok(body.to_vec());
            }
            Err(NetError::Http(format!(
                "brotli decompression failed: {e} (body len={}, first 8 bytes={:02x?})",
                body.len(),
                &body[..body.len().min(8)]
            )))
        }
    }
}

fn decompress_zstd(body: &[u8], cap: usize) -> Result<Vec<u8>, NetError> {
    let decoder = zstd::stream::Decoder::new(body)
        .map_err(|e| NetError::Http(format!("zstd decompression failed: {e}")))?;
    let mut out = Vec::new();
    read_capped(decoder, cap, &mut out)
        .map_err(|e| NetError::Http(format!("zstd decompression failed: {e}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn gzip_roundtrip() {
        let original = b"hello world, this is a test of gzip compression";
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(original).unwrap();
        let compressed = encoder.finish().unwrap();
        let result = decompress(&compressed, "gzip").unwrap();
        assert_eq!(result, original);
    }

    #[test]
    fn brotli_roundtrip() {
        let original = b"hello world, this is a test of brotli compression";
        let mut compressed = Vec::new();
        {
            let mut encoder = brotli::CompressorWriter::new(&mut compressed, 4096, 6, 22);
            encoder.write_all(original).unwrap();
        }
        let result = decompress(&compressed, "br").unwrap();
        assert_eq!(result, original);
    }

    #[test]
    fn gzip_bomb_is_refused() {
        // 8 MiB of zeros compresses to a few kilobytes.
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        encoder.write_all(&vec![0u8; 8 * 1024 * 1024]).unwrap();
        let compressed = encoder.finish().unwrap();
        assert!(compressed.len() < 64 * 1024);
        let err = decompress_capped(&compressed, "gzip", 1024 * 1024)
            .unwrap_err()
            .to_string();
        assert!(err.contains("too large"), "{err}");
        assert_eq!(
            decompress_capped(&compressed, "gzip", 8 * 1024 * 1024)
                .unwrap()
                .len(),
            8 * 1024 * 1024
        );
    }

    #[test]
    fn brotli_and_zstd_bombs_are_refused() {
        let zeros = vec![0u8; 4 * 1024 * 1024];
        let mut br = Vec::new();
        {
            let mut encoder = brotli::CompressorWriter::new(&mut br, 4096, 6, 22);
            encoder.write_all(&zeros).unwrap();
        }
        assert!(decompress_capped(&br, "br", 1024 * 1024).is_err());
        let zs = zstd::stream::encode_all(&zeros[..], 3).unwrap();
        assert!(decompress_capped(&zs, "zstd", 1024 * 1024).is_err());
        assert_eq!(decompress_capped(&zs, "zstd", zeros.len()).unwrap(), zeros);
    }

    #[test]
    fn identity_passthrough() {
        let data = b"no compression";
        let result = decompress(data, "identity").unwrap();
        assert_eq!(result, data);
    }

    #[test]
    fn empty_encoding_passthrough() {
        let data = b"no encoding header";
        let result = decompress(data, "").unwrap();
        assert_eq!(result, data);
    }
}
