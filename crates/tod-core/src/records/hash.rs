//! The content hash.

#[derive(serde::Serialize, serde::Deserialize)]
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

/// The content hash of bytes given in pieces: `finish` equals `ContentHash::of` of the pieces joined in the
/// order given, and no joined copy is made.
#[derive(Debug, Clone, Default)]
pub struct ContentHasher(blake3::Hasher);

impl ContentHasher {
    /// Adds `bytes` behind the pieces given so far.
    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    /// The hash of every piece given, in order.
    #[must_use]
    pub fn finish(&self) -> ContentHash {
        ContentHash(*self.0.finalize().as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::{ContentHash, ContentHasher};

    #[test]
    fn pieces_hash_as_their_join() {
        let pieces: [&[u8]; 4] = [b"rules ", b"", b"checkpoint\n", b"\xff append"];
        let mut hasher = ContentHasher::default();
        for piece in pieces {
            hasher.update(piece);
        }
        assert_eq!(hasher.finish(), ContentHash::of(&pieces.concat()));
        assert_eq!(ContentHasher::default().finish(), ContentHash::of(b""));
    }

    /// BLAKE3 of the empty input, from the official test vectors (input length 0).
    const EMPTY: &str = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";

    #[test]
    fn empty_input_matches_the_published_vector() {
        let digest = blake3::Hash::from_bytes(*ContentHash::of(b"").as_bytes());
        assert_eq!(digest.to_hex().as_str(), EMPTY);
    }

    #[test]
    fn bytes_are_hashed_exactly_as_given() {
        let bytes = b" Payload \xff\x00\n";
        assert_eq!(
            ContentHash::of(bytes).as_bytes(),
            blake3::hash(bytes).as_bytes()
        );
        assert_ne!(ContentHash::of(b"payload1"), ContentHash::of(b"payload2"));
        assert_ne!(ContentHash::of(b"payload"), ContentHash::of(b"payload "));
    }
}
