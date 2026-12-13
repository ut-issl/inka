//! Lowercase hexadecimal, the one spelling of every hash and challenge the
//! issuer hands out.

use std::fmt::Write;

/// `bytes` in lowercase hexadecimal.
#[must_use]
pub fn encode(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // Writing to a String does not fail.
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// Whether `text` is `len` bytes in lowercase hexadecimal.
#[must_use]
pub fn is_lower_hex(text: &str, len: usize) -> bool {
    text.len() == len * 2
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::{encode, is_lower_hex};

    #[test]
    fn encodes_in_lowercase() {
        assert_eq!(encode(&[0x00, 0xab, 0x0f]), "00ab0f");
    }

    #[test]
    fn tells_lower_hex_of_a_length() {
        assert!(is_lower_hex("00ab0f", 3));
        assert!(!is_lower_hex("00AB0F", 3));
        assert!(!is_lower_hex("00ab0", 3));
        assert!(!is_lower_hex("00ab0g", 3));
    }
}
