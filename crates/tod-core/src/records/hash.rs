//! The content hash.

/// The BLAKE3 digest of a byte string: 32 bytes, equal for equal bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentHash([u8; 32]);

impl ContentHash {
    /// The hash of `bytes`, exactly as given.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        Self(*blake3::hash(bytes).as_bytes())
    }

    /// The digest's 32 bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::ContentHash;

    /// BLAKE3 of the empty input, from the official test vectors (input length 0).
    const EMPTY: &str = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";

    #[test]
    fn empty_input_matches_the_published_vector() {
        let hex: String = ContentHash::of(b"")
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hex, EMPTY);
    }

    #[test]
    fn equal_bytes_give_equal_hashes() {
        assert_eq!(ContentHash::of(b"payload"), ContentHash::of(b"payload"));
        assert_ne!(ContentHash::of(b"payload"), ContentHash::of(b"payload "));
    }
}
