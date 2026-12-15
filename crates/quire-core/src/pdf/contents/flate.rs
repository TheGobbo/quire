//! lopdf tolerates damaged Flate streams by returning partial output. A prefix
//! ending inside a PDF token can also hide the next member of a /Contents array.

use flate2::{Decompress, FlushDecompress, Status};
use lopdf::{DecompressError, Error};

pub(super) struct Inflated {
    pub bytes: Vec<u8>,
    pub recovered: bool,
}

pub(super) fn complete(input: &[u8], limit: usize, peak: &mut usize) -> lopdf::Result<Inflated> {
    let mut bytes = Vec::new();
    let recovered = inflate(input, limit, peak, Some(&mut bytes))?;
    Ok(Inflated { bytes, recovered })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Check {
    Complete,
    Damaged,
    Unverified,
}

/// Pass-through retains the original wrapper even when its checksum is wrong.
/// Only joining needs the decoded bytes and the guarded recovery attempt.
pub(super) fn check(input: &[u8], limit: usize) -> Check {
    match inflate(input, limit, &mut 0, None) {
        Ok(_) => Check::Complete,
        Err(Error::InvalidStream(_)) => Check::Damaged,
        Err(_) => Check::Unverified,
    }
}

fn inflate(
    mut input: &[u8],
    limit: usize,
    peak: &mut usize,
    mut output: Option<&mut Vec<u8>>,
) -> lopdf::Result<bool> {
    let mut decoder = Decompress::new(true);
    let mut recovered = false;
    let mut buffer = [0; 8192];
    loop {
        let start = decoder.total_in() as usize;
        let before = decoder.total_out() as usize;
        let capacity = buffer.len().min(limit - before + 1);
        let status = decoder.decompress(
            &input[start..],
            &mut buffer[..capacity],
            FlushDecompress::None,
        );
        let consumed = decoder.total_in() as usize;
        let size = decoder.total_out() as usize;
        if size > limit {
            return Err(DecompressError::MemoryLimitExceeded { limit }.into());
        }
        *peak = (*peak).max(size);
        let written = size - before;
        if let Some(bytes) = &mut output {
            bytes.extend_from_slice(&buffer[..written]);
        }
        match status {
            Ok(Status::StreamEnd) if !recovered || consumed == input.len() => {
                return Ok(recovered);
            }
            Ok(Status::Ok | Status::BufError) if consumed > start || written > 0 => {}
            Err(error) if error.needs_dictionary().is_some() => {
                return Err(Error::Unimplemented("Flate preset dictionary"));
            }
            // Require both the zlib reader to reach the end of the wrapper
            // and the raw reader to finish exactly between the two-byte
            // header and the four-byte Adler-32. Never accept a prefix.
            Err(_) if !recovered && consumed == input.len() && input.len() > 6 => {
                let Some(bytes) = &mut output else {
                    return Err(Error::InvalidStream("invalid Flate member".into()));
                };
                input = &input[2..input.len() - 4];
                bytes.clear();
                decoder = Decompress::new(false);
                recovered = true;
            }
            _ => return Err(Error::InvalidStream("incomplete Flate member".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::{Compression, write::ZlibEncoder};

    use super::*;

    fn encode(payload: &[u8], level: Compression) -> Vec<u8> {
        let mut encoder = ZlibEncoder::new(Vec::new(), level);
        encoder.write_all(payload).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn only_complete_zlib_members_can_recover_a_bad_trailer() {
        for level in [Compression::none(), Compression::fast()] {
            for size in [0, 17, 8191, 8192, 8193, 100_000] {
                let payload: Vec<_> = b"(preserve the entire token) Tj "
                    .iter()
                    .copied()
                    .cycle()
                    .take(size)
                    .collect();
                let mut input = encode(&payload, level);
                for recovered in [false, true] {
                    if recovered {
                        *input.last_mut().unwrap() ^= 0xff;
                    }
                    assert_eq!(
                        check(&input, size),
                        if recovered {
                            Check::Damaged
                        } else {
                            Check::Complete
                        }
                    );
                    let mut peak = 0;
                    let output = complete(&input, size, &mut peak).unwrap();
                    assert!(output.bytes == payload);
                    assert_eq!(output.recovered, recovered);
                    assert_eq!(peak, size);
                    if size > 0 {
                        assert_eq!(check(&input, size - 1), Check::Unverified);
                        assert!(matches!(
                            complete(&input, size - 1, &mut 0),
                            Err(Error::Decompress(
                                DecompressError::MemoryLimitExceeded { .. }
                            ))
                        ));
                    }
                    for cut in [0, 1, input.len() / 2, input.len() - 4, input.len() - 1] {
                        assert_eq!(check(&input[..cut], size), Check::Damaged);
                        assert!(complete(&input[..cut], size, &mut 0).is_err());
                    }
                }
                let raw = &input[2..input.len() - 4];
                assert!(complete(raw, size, &mut 0).is_err());
                let mut invalid = input.clone();
                invalid[0] ^= 1;
                assert!(complete(&invalid, size, &mut 0).is_err());
                let mut extra = input.clone();
                extra.insert(extra.len() - 4, 0);
                assert!(complete(&extra, size, &mut 0).is_err());
                input.push(b' ');
                assert!(complete(&input, size, &mut 0).is_err());
            }
        }
    }
}
