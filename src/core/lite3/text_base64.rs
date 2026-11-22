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
    let len = decode_slice(input, &mut output).map_err(|err| {
        Error::new(ErrorKind::Corrupt)
            .with_message("invalid base64 in text message body")
            .with_source(err)
    })?;
    output.truncate(len);
    Ok(output)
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
