//! The key that logins are encrypted for, in `data/config/private.pem`.

use crate::Result;
use base64::{Engine, prelude::BASE64_STANDARD as BASE64};
use num_bigint::BigUint;
use std::path::Path;

pub struct Key {
    modulus: BigUint,
    secret: BigUint,
}

/// One value of DER: its tag, what is in it, and what follows.
fn value(der: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&[tag, short], rest) = der.split_first_chunk()?;
    let (len, rest) = match short {
        0..0x80 => (short as usize, rest),
        _ => {
            let (len, rest) = rest.split_at_checked((short & 0x7f) as usize).filter(|l| l.0.len() <= 4)?;
            (len.iter().fold(0, |len, &b| len << 8 | b as usize), rest)
        }
    };
    let (inside, rest) = rest.split_at_checked(len)?;
    Some((tag, inside, rest))
}

impl Key {
    pub fn load(file: &Path) -> Result<Self> {
        let pem = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        Self::parse(&pem).ok_or_else(|| format!("{} is no RSA key", file.display()).into())
    }

    fn parse(pem: &str) -> Option<Self> {
        let text: String = pem.lines().map(str::trim).filter(|l| !l.starts_with("-----")).collect();
        let der = BASE64.decode(text).ok()?;
        let (_, inside, _) = value(&der)?;
        let (_, _version, rest) = value(inside)?;
        let (tag, first, after) = value(rest)?;
        // The newer form tells first what kind of key it is, and then has the older form inside.
        if tag == 0x30 {
            let (_, older, _) = value(after)?;
            let (_, inside, _) = value(older)?;
            let (_, _version, rest) = value(inside)?;
            let (_, modulus, rest) = value(rest)?;
            return Self::of(modulus, rest);
        }
        Self::of(first, after)
    }
    fn of(modulus: &[u8], rest: &[u8]) -> Option<Self> {
        let (_, _exponent, rest) = value(rest)?;
        let (_, secret, _) = value(rest)?;
        Some(Key { modulus: BigUint::from_bytes_be(modulus), secret: BigUint::from_bytes_be(secret) })
    }

    pub fn decrypt(&self, data: &[u8]) -> Vec<u8> {
        BigUint::from_bytes_be(data).modpow(&self.secret, &self.modulus).to_bytes_be()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The textbook key: 3233 = 61 * 53, 17 and 413.
    #[test]
    fn both_forms() {
        let older = [0x30, 14, 2, 1, 0, 2, 2, 0x0c, 0xa1, 2, 1, 17, 2, 2, 0x01, 0x9d];
        let mut newer = vec![0x30, 27, 2, 1, 0, 0x30, 4, 6, 0, 5, 0, 4, 16];
        newer.extend(older);
        for der in [&older[..], &newer[..]] {
            let pem = format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", BASE64.encode(der));
            assert_eq!(Key::parse(&pem).unwrap().decrypt(&[0x0a, 0xe6]), [65]);
        }
        assert!(Key::parse("nonsense").is_none());
    }
}
