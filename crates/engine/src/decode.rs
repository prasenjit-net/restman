use std::io::{self, Read};

/// Undo the encodings listed in `Content-Encoding`. Unknown ones are left for
/// the user to see.
pub(crate) fn decode(encodings: &str, body: Vec<u8>) -> io::Result<Vec<u8>> {
    let mut body = body;
    // Responses to HEAD and empty replies may still name an encoding.
    if body.is_empty() {
        return Ok(body);
    }
    for encoding in encodings.rsplit(',') {
        body = match encoding.trim().to_ascii_lowercase().as_str() {
            "gzip" | "x-gzip" => read(flate2::read::MultiGzDecoder::new(&body[..]))?,
            // Servers disagree on whether deflate has a zlib header.
            "deflate" => read(flate2::read::ZlibDecoder::new(&body[..]))
                .or_else(|_| read(flate2::read::DeflateDecoder::new(&body[..])))?,
            "br" => read(brotli_decompressor::Decompressor::new(&body[..], 4096))?,
            "" | "identity" => body,
            _ => return Ok(body),
        };
    }
    Ok(body)
}

fn read(mut decoder: impl Read) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    decoder.read_to_end(&mut out)?;
    Ok(out)
}
