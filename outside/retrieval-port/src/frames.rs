//! Frames encode integers most significant byte first and ids as 16 raw bytes.
//! Each text starts with its UTF-8 byte count; each list starts with its element count. Both counts occupy four bytes.

#[derive(Default)]
pub struct Out(pub Vec<u8>);

impl Out {
    pub fn tag(tag: u8) -> Self {
        Self(vec![tag])
    }

    pub fn byte(mut self, value: u8) -> Self {
        self.0.push(value);
        self
    }

    pub fn word(mut self, value: u32) -> Self {
        self.0.extend(value.to_be_bytes());
        self
    }

    pub fn long(mut self, value: u64) -> Self {
        self.0.extend(value.to_be_bytes());
        self
    }

    pub fn id(mut self, id: [u8; 16]) -> Self {
        self.0.extend(id);
        self
    }

    pub fn bytes(self, bytes: &[u8]) -> Self {
        let mut out = self.word(u32::try_from(bytes.len()).unwrap_or(u32::MAX));
        out.0.extend(bytes);
        out
    }

    pub fn text(self, text: &str) -> Self {
        self.bytes(text.as_bytes())
    }

    pub fn texts<'a>(self, texts: impl ExactSizeIterator<Item = &'a str>) -> Self {
        let out = self.word(u32::try_from(texts.len()).unwrap_or(u32::MAX));
        texts.fold(out, Self::text)
    }
}

pub struct In<'a>(pub &'a [u8]);

impl<'a> In<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(head)
    }

    pub fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    pub fn word(&mut self) -> Option<u32> {
        let bytes = self.take(4)?.try_into().ok()?;
        Some(u32::from_be_bytes(bytes))
    }

    pub fn long(&mut self) -> Option<u64> {
        let bytes = self.take(8)?.try_into().ok()?;
        Some(u64::from_be_bytes(bytes))
    }

    pub fn id(&mut self) -> Option<[u8; 16]> {
        self.take(16)?.try_into().ok()
    }

    pub fn bytes(&mut self) -> Option<&'a [u8]> {
        let count = usize::try_from(self.word()?).ok()?;
        self.take(count)
    }

    pub fn text(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?.to_vec()).ok()
    }

    pub fn texts(&mut self) -> Option<Vec<String>> {
        (0..self.word()?).map(|_| self.text()).collect()
    }
}

pub const BIND: u8 = 1;
pub const FIND: u8 = 2;
pub const READ: u8 = 3;
pub const REPLY: u8 = 0x80;
