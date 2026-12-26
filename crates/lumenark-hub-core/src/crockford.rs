//! Crockford base32 encoding for pairing and recovery codes (M1 design §6–§7).
//! The alphabet excludes I, L, O, U to avoid transcription mistakes.

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Encode bytes as Crockford base32, most-significant bits first; a final
/// partial group is zero-padded on the right.
pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut buffer: u32 = 0;
    let mut bits: u8 = 0;
    for &byte in bytes {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            let index = ((buffer >> bits) & 0x1F) as usize;
            out.push(ALPHABET[index] as char);
        }
    }
    if bits > 0 {
        let index = ((buffer << (5 - bits)) & 0x1F) as usize;
        out.push(ALPHABET[index] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vectors() {
        assert_eq!(encode(&[0x00]), "00");
        assert_eq!(encode(&[0xFF]), "ZW");
        assert_eq!(encode(&[0x12, 0x34]), "28T0");
        assert_eq!(encode(b""), "");
    }

    #[test]
    fn alphabet_excludes_ambiguous_letters() {
        let encoded = encode(&[0xFF; 64]);
        for c in encoded.chars() {
            assert!(!"ILOU".contains(c));
        }
    }
}
