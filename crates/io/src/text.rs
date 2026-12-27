//! Name hashes and the packed chat alphabet.

/// Packs a name into base 37. Only the first 12 characters count.
pub fn to_userhash(name: &str) -> i64 {
    let mut l = name.chars().take(12).fold(0i64, |l, c| {
        l * 37
            + match c {
                'A'..='Z' => c as i64 - 'A' as i64 + 1,
                'a'..='z' => c as i64 - 'a' as i64 + 1,
                '0'..='9' => c as i64 - '0' as i64 + 27,
                _ => 0,
            }
    });
    while l != 0 && l % 37 == 0 {
        l /= 37;
    }
    l
}

pub fn from_userhash(mut hash: i64) -> String {
    const CHARS: &[u8; 37] = b"_abcdefghijklmnopqrstuvwxyz0123456789";
    if !(0..6_582_952_005_840_035_281).contains(&hash) || hash % 37 == 0 {
        return "invalid_name".into();
    }
    let mut out = Vec::with_capacity(12);
    while hash != 0 {
        out.push(CHARS[(hash % 37) as usize] as char);
        hash /= 37;
    }
    out.iter().rev().collect()
}

/// `some_name` to `Some Name`.
pub fn to_screen_name(name: &str) -> String {
    let mut upper = true;
    name.chars()
        .map(|c| {
            let out = if c == '_' { ' ' } else if upper { c.to_ascii_uppercase() } else { c };
            upper = c == '_';
            out
        })
        .collect()
}

pub fn screen_name_of(hash: i64) -> String {
    to_screen_name(&from_userhash(hash))
}

const TABLE: [char; 61] = [
    ' ', 'e', 't', 'a', 'o', 'i', 'h', 'n', 's', 'r', 'd', 'l', 'u', 'm', 'w', 'c', 'y', 'f', 'g', 'p', 'b', 'v', 'k', 'x', 'j', 'q',
    'z', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', ' ', '!', '?', '.', ',', ':', ';', '(', ')', '-', '&', '*', '\\', '\'', '@',
    '#', '+', '=', '£', '$', '%', '"', '[', ']',
];

/// Unpacks nibble-coded chat and restores sentence capitals.
pub fn unpack_chat(packed: &[u8]) -> String {
    let mut out = String::with_capacity(packed.len() * 2);
    let mut pending: Option<usize> = None;
    let mut upper = true;
    for nibble in packed.iter().flat_map(|b| [(b >> 4) as usize, (b & 0xf) as usize]) {
        let index = match pending.take() {
            Some(high) => ((high << 4) + nibble).wrapping_sub(195),
            None if nibble < 13 => nibble,
            None => {
                pending = Some(nibble);
                continue;
            }
        };
        let Some(&c) = TABLE.get(index) else { continue };
        if upper && c.is_ascii_lowercase() {
            out.push(c.to_ascii_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
        if matches!(c, '.' | '!' | '?') {
            upper = true;
        }
    }
    out
}

/// Packs at most `limit` characters of chat, and no more than fit in a packet.
pub fn pack_chat(text: &str, limit: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pending: Option<usize> = None;
    for c in text.chars().take(limit).flat_map(char::to_lowercase) {
        let mut code = TABLE.iter().position(|&t| t == c).unwrap_or(0);
        if code > 12 {
            code += 195;
        }
        if out.len() >= 239 {
            break;
        }
        match (pending, code < 13) {
            (None, true) => pending = Some(code),
            (None, false) => out.push(code as u8),
            (Some(p), true) => {
                out.push((p << 4 | code) as u8);
                pending = None;
            }
            (Some(p), false) => {
                out.push((p << 4 | code >> 4) as u8);
                pending = Some(code & 0xf);
            }
        }
    }
    if let Some(p) = pending {
        out.push((p << 4) as u8);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(from_userhash(to_userhash("Zezima")), "zezima");
        assert_eq!(screen_name_of(to_userhash("the great_1")), "The Great 1");
        assert_eq!(from_userhash(0), "invalid_name");
    }

    #[test]
    fn chat() {
        for s in ["Hello there. How are you? Fine!", "Buying 100 coal, 50gp each :)", "Zzz"] {
            assert_eq!(unpack_chat(&pack_chat(s, 80)).trim_end(), s);
        }
    }
}
