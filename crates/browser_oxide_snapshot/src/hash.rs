//! FNV-1a 64-bit: small, dependency-free and stable across runs, platforms
//! and compiler versions (unlike `std::hash`), which ids and fingerprints need.

const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const PRIME: u64 = 0x0000_0100_0000_01b3;

#[derive(Clone, Copy)]
pub(crate) struct Fnv(u64);

impl Fnv {
    pub(crate) fn new() -> Self {
        Self(OFFSET)
    }

    pub(crate) fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= u64::from(*b);
            self.0 = self.0.wrapping_mul(PRIME);
        }
    }

    /// Write a field followed by a separator, so `("ab","c")` and
    /// `("a","bc")` hash differently.
    pub(crate) fn field(&mut self, s: &str) {
        self.write(s.as_bytes());
        self.write(&[0xff]);
    }

    pub(crate) fn finish(self) -> u64 {
        self.0
    }
}

pub(crate) fn hex(v: u64) -> String {
    format!("{v:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vector() {
        // FNV-1a 64 of "a" is af63dc4c8601ec8c.
        let mut h = Fnv::new();
        h.write(b"a");
        assert_eq!(hex(h.finish()), "af63dc4c8601ec8c");
    }

    #[test]
    fn fields_are_separated() {
        let mut a = Fnv::new();
        a.field("ab");
        a.field("c");
        let mut b = Fnv::new();
        b.field("a");
        b.field("bc");
        assert_ne!(a.finish(), b.finish());
    }
}
