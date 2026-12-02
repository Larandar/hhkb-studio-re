//! Hex byte strings, as typed on the AT console.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HexError {
    Empty,
    OddLength,
    BadChar,
    TooLong,
}

fn nibble(c: u8) -> Result<u8, HexError> {
    match c {
        b'0'..=b'9' => Ok(c - b'0'),
        b'a'..=b'f' => Ok(c - b'a' + 10),
        b'A'..=b'F' => Ok(c - b'A' + 10),
        _ => Err(HexError::BadChar),
    }
}

/// Decodes `s` (case-insensitive, two digits per byte) into the front of
/// `out`, returning the byte count.
pub fn parse_hex_bytes(s: &str, out: &mut [u8]) -> Result<usize, HexError> {
    let s = s.as_bytes();
    if s.is_empty() {
        return Err(HexError::Empty);
    }
    if s.len() % 2 != 0 {
        return Err(HexError::OddLength);
    }
    let n = s.len() / 2;
    if n > out.len() {
        return Err(HexError::TooLong);
    }
    for (dst, pair) in out.iter_mut().zip(s.chunks_exact(2)) {
        *dst = nibble(pair[0])? << 4 | nibble(pair[1])?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mixed_case() {
        let mut out = [0u8; 4];
        assert_eq!(parse_hex_bytes("FD03aB", &mut out), Ok(3));
        assert_eq!(&out[..3], &[0xFD, 0x03, 0xAB]);
    }

    #[test]
    fn rejects_empty() {
        let mut out = [0u8; 4];
        assert_eq!(parse_hex_bytes("", &mut out), Err(HexError::Empty));
    }

    #[test]
    fn rejects_odd_length() {
        let mut out = [0u8; 4];
        assert_eq!(parse_hex_bytes("FDA", &mut out), Err(HexError::OddLength));
    }

    #[test]
    fn rejects_non_hex() {
        let mut out = [0u8; 4];
        assert_eq!(parse_hex_bytes("FG", &mut out), Err(HexError::BadChar));
        assert_eq!(parse_hex_bytes("0x", &mut out), Err(HexError::BadChar));
    }

    #[test]
    fn rejects_too_long() {
        let mut out = [0u8; 2];
        assert_eq!(parse_hex_bytes("010203", &mut out), Err(HexError::TooLong));
        assert_eq!(parse_hex_bytes("0102", &mut out), Ok(2));
    }
}
