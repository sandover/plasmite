use std::io;

use base64::{EncodeSliceError, Engine, engine::general_purpose::STANDARD};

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

fn encode_slice(input: &[u8], output: &mut [u8]) -> Result<usize, EncodeSliceError> {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    if input.len() >= 96 {
        return simd().encode_slice(input, output);
    }
    STANDARD.encode_slice(input, output)
}
