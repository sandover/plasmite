use std::io;

use base64::{DecodeSliceError, EncodeSliceError, Engine, engine::general_purpose::STANDARD};

use crate::core::error::{Error, ErrorKind};

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn simd() -> &'static base64::engine::Simd {
    use base64::engine::{Simd, general_purpose::PAD};
    static ENGINE: std::sync::LazyLock<Simd> = std::sync::LazyLock::new(|| Simd::standard(PAD));
    &ENGINE
}

pub(crate) fn append_quoted(input: &[u8], output: &mut Vec<u8>) -> io::Result<()> {
    let len = base64::encoded_len(input.len(), true)
        .and_then(|len| len.checked_add(2))
        .ok_or_else(|| io::Error::other("encoded byte field is too large"))?;
    output.try_reserve(len).map_err(io::Error::other)?;
    let start = output.len();
    output.resize(start + len, b'"');
    let destination = &mut output[start + 1..start + len - 1];
    let written = encode_slice(input, destination);
    match written {
        Ok(written) if written == len - 2 => Ok(()),
        _ => {
            output.truncate(start);
            Err(io::Error::other("could not encode byte field"))
        }
    }
}

pub(crate) fn decode(input: &[u8]) -> Result<Vec<u8>, Error> {
    let capacity = base64::decoded_len_estimate(input.len());
    let mut output = Vec::new();
    output.try_reserve_exact(capacity).map_err(|err| {
        Error::new(ErrorKind::Internal)
            .with_message("could not allocate decoded byte field")
            .with_source(err)
    })?;
    output.resize(capacity, 0);
    let len = decode_slice(input, &mut output).map_err(invalid_encoding)?;
    output.truncate(len);
    Ok(output)
}

fn invalid_encoding(error: DecodeSliceError) -> Error {
    Error::new(ErrorKind::Corrupt)
        .with_message("invalid base64 in text message body")
        .with_source(error)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn validate(input: &[u8]) -> Result<(), Error> {
    // Reuse the regular decoder with bounded scratch space. Every nonfinal
    // chunk contains whole groups of four and must decode without padding.
    const CHUNK: usize = 4096;
    let mut scratch = [0; CHUNK / 4 * 3];
    let mut chunks = input.chunks(CHUNK).peekable();
    while let Some(chunk) = chunks.next() {
        let len = decode_slice(chunk, &mut scratch).map_err(invalid_encoding)?;
        if chunks.peek().is_some() && len != scratch.len() {
            return Err(invalid_encoding(DecodeSliceError::DecodeError(
                base64::DecodeError::InvalidPadding,
            )));
        }
    }
    Ok(())
}

fn encode_slice(input: &[u8], output: &mut [u8]) -> Result<usize, EncodeSliceError> {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    if input.len() >= 96 {
        return simd().encode_slice(input, output);
    }
    STANDARD.encode_slice(input, output)
}

fn decode_slice(input: &[u8], output: &mut [u8]) -> Result<usize, DecodeSliceError> {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    if input.len() >= 132 {
        return simd().decode_slice(input, output);
    }
    STANDARD.decode_slice(input, output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_standard_at_boundaries_and_on_all_bytes() {
        let mut state = 123456789u32;
        let mut random_byte = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 12) as u8
        };
        for len in (0..300).chain([1024, 4095, 4096, 4097, 16384]) {
            let source = (0..len).map(|_| random_byte()).collect::<Vec<_>>();
            let mut out = b"xyz".to_vec();
            append_quoted(&source, &mut out).unwrap();
            assert_eq!(&out[..4], b"xyz\"");
            assert_eq!(out.last(), Some(&b'"'));
            let encoded = &out[4..out.len() - 1];
            assert_eq!(encoded, STANDARD.encode(&source).as_bytes(), "{len}");
            assert_eq!(decode(encoded).unwrap(), source, "{len}");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn validation_matches_decode_across_chunk_boundaries() {
        for len in [0, 1, 2, 3, 3070, 3071, 3072, 3073, 6144, 6145] {
            let encoded = STANDARD.encode(vec![0x41; len]);
            assert!(validate(encoded.as_bytes()).is_ok());
        }
        for join in [4092, 4096, 4100] {
            let mut encoded = STANDARD.encode(vec![0x41; join / 4 * 3 - 1]);
            encoded.push_str("QQ==");
            assert!(validate(encoded.as_bytes()).is_err());
        }
        let mut encoded = STANDARD.encode(vec![0x41; 3073]).into_bytes();
        for position in [0, 4095, 4096, 4097, 4098, 4099] {
            let original = encoded[position];
            for invalid in *b"!=AB\n" {
                encoded[position] = invalid;
                assert_eq!(validate(&encoded).is_ok(), decode(&encoded).is_ok());
            }
            encoded[position] = original;
        }
        assert!(validate(&encoded[..encoded.len() - 1]).is_err());
    }

    #[test]
    fn rejects_noncanonical_characters_padding_and_bits() {
        let original = STANDARD.encode(vec![0x41; 160]).into_bytes();
        for position in 0..original.len() {
            for bad in [b'=', b'!', b'\n', b'_', b'-', 0xff, b'A', b'b'] {
                let mut invalid = original.clone();
                invalid[position] = bad;
                match (decode(&invalid), STANDARD.decode(&invalid)) {
                    (Ok(a), Ok(b)) => assert_eq!(a, b),
                    (Err(_), Err(_)) => {}
                    samples => panic!("position {position}, byte {bad}, results {samples:?}"),
                }
            }
        }
        assert!(decode(&original[..original.len() - 1]).is_err());
    }
}
