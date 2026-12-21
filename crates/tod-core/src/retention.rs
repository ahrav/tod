//! `Content` holds the bytes of one connector read, and its debug text shows their count alone.

use std::fmt;

/// `Content` holds the bytes of one connector read. `Debug` formats the byte count as `Content(N bytes)`.
#[derive(Clone, PartialEq, Eq)]
pub struct Content(Vec<u8>);

impl Content {
    #[must_use]
    pub const fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Content {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Content({} bytes)", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::Content;

    #[test]
    fn a_content_prints_its_length_alone() {
        let token = b"canary-41";
        let content = Content::new([b"left ".as_slice(), token].concat());
        let text = format!("{content:?}");
        let hex: String = token.iter().map(|byte| format!("{byte:02x}")).collect();
        let decimal: Vec<String> = token.iter().map(u8::to_string).collect();
        assert_eq!(text, "Content(14 bytes)");
        assert!(
            !text.contains("canary"),
            "the text holds no byte of the token"
        );
        assert!(!text.contains(&hex), "the text holds no hex of the token");
        assert!(
            !text.contains(&decimal.join(", ")),
            "the text holds no decimal of the token's bytes"
        );
        let other = Content::new(vec![0; 14]);
        assert_eq!(
            format!("{other:?}"),
            text,
            "equal lengths print equal texts"
        );
        assert_ne!(other, content, "equality compares the bytes");
        assert_eq!((content.len(), content.is_empty()), (14, false));
        assert!(Content::new(Vec::new()).is_empty());
    }
}
