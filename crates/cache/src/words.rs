//! The filter for bad language and addresses in what players say, the same as in the original.

use lc_io::{JagError, JagFile, Reader};
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

struct Word {
    chars: Vec<u8>,
    /// Its letters, one bit each. Most words are ruled out by a letter that the text does not have.
    letters: u32,
}

#[derive(Default)]
pub struct WordFilter {
    /// Each with the neighbours (before, after) that make it harmless, in order.
    bad: Vec<(Word, Vec<(i8, i8)>)>,
    domains: Vec<Word>,
    /// Each with how sure one must be that it is part of an address.
    endings: Vec<(u8, Word)>,
    /// Parts of real words, up to three letters each, as numbers in order.
    fragments: Vec<u16>,
    /// What was filtered lately: everyone nearby hears the same.
    recent: Mutex<HashMap<Box<str>, Box<str>>>,
}

const RECENT: usize = 256;
const HARMLESS: [&[u8]; 10] = [b"cook", b"cook's", b"cooks", b"seeks", b"sheet", b"woop", b"woops", b"faq", b"noob", b"noobs"];
/// Only two characters outside ASCII are let through, so a byte is enough for each.
const POUND: u8 = 0xa3;
const EURO: u8 = 0x80;

impl WordFilter {
    pub fn load(archive: &JagFile) -> Result<Self, JagError> {
        fn list<T>(data: &[u8], mut entry: impl FnMut(&mut Reader) -> T) -> Vec<T> {
            let mut r = Reader::new(data);
            // Every entry takes a byte or more, whatever the count says.
            let count = (r.g4().max(0) as usize).min(data.len());
            (0..count).map(|_| entry(&mut r)).collect()
        }
        fn word(r: &mut Reader) -> Word {
            let len = r.g1() as usize;
            let chars = r.gdata(len).to_vec();
            let letters = chars.iter().filter(|c| c.is_ascii_lowercase()).fold(0, |all, c| all | 1 << (c - b'a'));
            Word { chars, letters }
        }
        let mut filter = WordFilter {
            bad: list(&archive.read("badenc.txt")?, |r| (word(r), (0..r.g1()).map(|_| (r.g1b() as i8, r.g1b() as i8)).collect())),
            domains: list(&archive.read("domainenc.txt")?, word),
            endings: list(&archive.read("tldlist.txt")?, |r| (r.g1() as u8, word(r))),
            fragments: list(&archive.read("fragmentsenc.txt")?, |r| r.g2() as u16),
            recent: Mutex::default(),
        };
        // They come in order, but some with a zero at the end, which would mislead a search.
        filter.fragments.sort_unstable();
        filter.bad.iter_mut().for_each(|(_, exceptions)| exceptions.sort_unstable());
        Ok(filter)
    }

    /// The text with stars in place of what should not be read.
    pub fn filter(&self, text: &str) -> String {
        let recent = || self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = recent().get(text) {
            return known.to_string();
        }
        let new = self.filter_new(text);
        let mut recent = recent();
        if recent.len() >= RECENT {
            recent.clear();
        }
        recent.insert(text.into(), new.as_str().into());
        new
    }

    fn filter_new(&self, text: &str) -> String {
        let tidy = tidy(text);
        let original = tidy.trim_ascii();
        let lower = original.to_ascii_lowercase();
        let mut chars = lower.clone();
        let there = letters_in(&chars);
        let possible = |word: &Word| word.letters & !there == 0;
        self.hide_endings(&mut chars, possible);
        for _ in 0..2 {
            for (word, exceptions) in self.bad.iter().rev().filter(|(word, _)| possible(word)) {
                self.hide_word(&mut chars, &word.chars, exceptions);
            }
        }
        self.hide_domains(&mut chars, possible);
        hide_ip_addresses(&mut chars);
        for word in HARMLESS {
            for (i, found) in lower.windows(word.len()).enumerate() {
                if found == word {
                    chars[i..i + word.len()].copy_from_slice(word);
                }
            }
        }
        restore_case(&mut chars, original);
        let shown = |&c: &u8| match c {
            POUND => '£',
            EURO => '€',
            c => c as char,
        };
        chars.trim_ascii().iter().map(shown).collect()
    }

    fn with_hidden(&self, chars: &[u8], word: &[u8]) -> Vec<u8> {
        let mut chars = chars.to_vec();
        self.hide_word(&mut chars, word, &[]);
        chars
    }

    fn hide_word(&self, chars: &mut [u8], word: &[u8], exceptions: &[(i8, i8)]) {
        let mut start = 0;
        while start + word.len() <= chars.len() {
            let m = match_word(chars, word, start);
            start += m.step;
            if !m.found {
                continue;
            }
            let (from, to) = (start - m.step, m.end);
            let hide = if m.split {
                self.stands_out(chars, from, to)
            } else {
                let near = |i: Option<usize>| neighbour(i.and_then(|i| chars.get(i)).copied().unwrap_or(b' '));
                exceptions.binary_search(&(near(from.checked_sub(1)), near(Some(to)))).is_err()
            };
            if !hide {
                continue;
            }
            // What is mostly digits is a number, not a word. Digits at the end do not count.
            let found = &chars[from..to];
            let letters = found.iter().filter(|c| c.is_ascii_alphabetic()).count();
            let counted = found.iter().rposition(u8::is_ascii_alphabetic).map_or(found.len(), |last| last + 1);
            let trailing = found.len() - counted;
            let digits = found.iter().filter(|c| c.is_ascii_digit()).count();
            if digits <= letters + trailing {
                chars[from..to].fill(b'*');
            } else {
                start = from + 1;
            }
        }
    }

    /// Whether letters with symbols between them are more than the ends and starts of harmless words.
    fn stands_out(&self, chars: &[u8], from: usize, to: usize) -> bool {
        let inside = |c: u8| !is_symbol(c) || c == b'\'';
        let part = |i: usize| chars.get(i).is_some_and(|&c| inside(c));
        let open_before = from > 0 && part(from - 1);
        if !open_before && !part(to) {
            return true;
        }
        let first = if open_before { from.saturating_sub(2) } else { from };
        (first..to).filter(|&i| part(i)).any(|i| {
            let len = (i..i + 3).take_while(|&i| part(i)).count();
            let whole = len == 3 || i == 0 || !part(i - 1);
            whole && !self.is_fragment(&chars[i..i + len])
        })
    }

    fn is_fragment(&self, part: &[u8]) -> bool {
        if part.iter().all(u8::is_ascii_digit) {
            return true;
        }
        let id = part.iter().rev().fold(0, |id, &c| {
            id * 38
                + match c {
                    b'a'..=b'z' => c - b'a' + 1,
                    b'\'' => 27,
                    _ => c - b'0' + 28,
                } as u32
        });
        u16::try_from(id).is_ok_and(|id| self.fragments.binary_search(&id).is_ok())
    }

    fn hide_domains(&self, chars: &mut [u8], possible: impl Fn(&Word) -> bool) {
        let (ats, dots) = (self.with_hidden(chars, b"(a)"), self.with_hidden(chars, b"dot"));
        for Word { chars: domain, .. } in self.domains.iter().rev().filter(|&word| possible(word)) {
            let mut start = 0;
            while start + domain.len() <= chars.len() {
                let (found, end, step) = match_address(chars, domain, start);
                if found && (before(chars, &ats, start, 3, b"@") > 2 || after(chars, &dots, end - 1, 3, b".,") > 2) {
                    chars[start..end].fill(b'*');
                }
                start += step;
            }
        }
    }

    fn hide_endings(&self, chars: &mut [u8], possible: impl Fn(&Word) -> bool) {
        let (dots, slashes) = (self.with_hidden(chars, b"dot"), self.with_hidden(chars, b"slash"));
        for (strictness, Word { chars: ending, .. }) in self.endings.iter().filter(|(_, word)| possible(word)) {
            let mut start = 0;
            while start + ending.len() <= chars.len() {
                let (found, end, step) = match_address(chars, ending, start);
                if found {
                    let dot = before(chars, &dots, start, 3, b",.");
                    let slash = after(chars, &slashes, end - 1, 5, b"\\/");
                    let hide = match strictness {
                        1 => dot > 0 && slash > 0,
                        2 => dot > 2 && slash > 0 || dot > 0 && slash > 2,
                        3 => dot > 0 && slash > 2,
                        _ => false,
                    };
                    if hide {
                        let from = if dot > 2 { address_start(chars, &dots, start, dot == 4) } else { start };
                        let to = if slash > 2 { address_end(chars, &slashes, end, slash == 4) } else { end };
                        chars[from..to].fill(b'*');
                    }
                }
                start += step;
            }
        }
    }
}

/// Characters as bytes, with one space for everything unknown and for more spaces in a row.
fn tidy(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        let c = match c {
            ' '..='\x7f' | '\n' | '\t' => c as u8,
            '£' => POUND,
            '€' => EURO,
            _ => b' ',
        };
        if c != b' ' || out.last() != Some(&b' ') {
            out.push(c);
        }
    }
    out
}

/// Capitals come back, but only at the start of a word or in a word of capitals.
fn restore_case(chars: &mut [u8], original: &[u8]) {
    let mut may_be_upper = true;
    for (c, &o) in chars.iter_mut().zip(original) {
        if *c != b'*' && o.is_ascii_uppercase() {
            *c = o;
        }
        if !c.is_ascii_alphabetic() {
            may_be_upper = true;
        } else if !may_be_upper {
            c.make_ascii_lowercase();
        } else if c.is_ascii_lowercase() {
            may_be_upper = false;
        }
    }
}

/// Four numbers up to 255 with no letters between them.
fn hide_ip_addresses(chars: &mut [u8]) {
    let (mut at, mut numbers, mut from) = (0, 0, 0);
    while let Some(start) = (at..chars.len()).find(|&i| chars[i].is_ascii_digit()) {
        if chars[at..start].iter().any(|&c| !is_filler(c)) {
            numbers = 0;
        }
        if numbers == 0 {
            from = start;
        }
        at = (start..chars.len()).find(|&i| !chars[i].is_ascii_digit()).unwrap_or(chars.len());
        let value = chars[start..at].iter().fold(0u32, |n, c| n.saturating_mul(10).saturating_add((c - b'0') as u32));
        numbers = if value <= 255 && at - start <= 8 { numbers + 1 } else { 0 };
        if numbers == 4 {
            chars[from..at].fill(b'*');
            numbers = 0;
        }
    }
}

struct Match {
    found: bool,
    end: usize,
    /// How far on to look next.
    step: usize,
    /// There are symbols between the letters.
    split: bool,
}

/// Looks for a word at a place, allowing for lookalikes, repeated letters and things in between.
fn match_word(chars: &[u8], word: &[u8], start: usize) -> Match {
    let (mut end, mut step, mut matched, mut fillers) = (start, 1, 0, 0);
    let (mut split, mut digit_as_letter, mut digit_between) = (false, false, false);
    while end < chars.len() && !(digit_as_letter && digit_between) {
        let (c, next) = (chars[end], chars.get(end + 1).copied().unwrap_or(0));
        let len = word.get(matched).map_or(0, |&w| lookalike(w, c, next));
        if len > 0 {
            digit_as_letter |= c.is_ascii_digit() || len == 2 && next.is_ascii_digit();
            end += len;
            matched += 1;
            continue;
        }
        if matched == 0 {
            break;
        }
        let len = lookalike(word[matched - 1], c, next);
        if len > 0 {
            end += len;
            step += (matched == 1) as usize;
            continue;
        }
        if matched >= word.len() || !is_filler(c) {
            break;
        }
        split |= is_symbol(c) && c != b'\'';
        digit_between |= c.is_ascii_digit();
        end += 1;
        fillers += 1;
        if fillers * 100 / (end - start) > 90 {
            break;
        }
    }
    Match { found: matched >= word.len() && !(digit_as_letter && digit_between), end, step, split }
}

/// Looks for a part of an address at a place: whether it is there, its end and how far on to look next.
fn match_address(chars: &[u8], word: &[u8], start: usize) -> (bool, usize, usize) {
    let (mut end, mut step, mut matched) = (start, 1, 0);
    while end < chars.len() {
        let (c, next) = (chars[end], chars.get(end + 1).copied().unwrap_or(0));
        let len = word.get(matched).map_or(0, |&w| address_lookalike(w, c, next));
        if len > 0 {
            end += len;
            matched += 1;
            continue;
        }
        if matched == 0 {
            break;
        }
        let len = address_lookalike(word[matched - 1], c, next);
        if len > 0 {
            end += len;
            step += (matched == 1) as usize;
        } else if matched >= word.len() || !is_symbol(c) {
            break;
        } else {
            end += 1;
        }
    }
    (matched >= word.len() && end > start, end, step)
}

/// How many characters, starting with `c`, look like the letter: none, one or two.
fn lookalike(letter: u8, c: u8, next: u8) -> usize {
    if letter == c {
        return 1;
    }
    let one = match letter {
        b'a' => matches!(c, b'4' | b'@' | b'^'),
        b'b' => matches!(c, b'6' | b'8'),
        b'c' => matches!(c, b'(' | b'<' | b'{' | b'['),
        b'e' => matches!(c, b'3' | EURO),
        b'f' => c == POUND,
        b'g' => matches!(c, b'9' | b'6' | b'q'),
        b'h' => c == b'#',
        b'i' => matches!(c, b'y' | b'l' | b'j' | b'1' | b'!' | b':' | b';' | b'|'),
        b'l' => matches!(c, b'1' | b'|' | b'i'),
        b'o' => matches!(c, b'0' | b'*'),
        b's' => matches!(c, b'5' | b'z' | b'$' | b'2'),
        b't' => matches!(c, b'7' | b'+'),
        b'u' => c == b'v',
        b'0' => c == b'o',
        b'1' => c == b'l',
        b',' => c == b'.',
        b'.' => c == b',',
        b'!' => c == b'i',
        _ => false,
    };
    if one {
        return 1;
    }
    let two = match letter {
        b'a' => matches!(&[c, next], b"/\\"),
        b'b' => matches!(&[c, next], b"13" | b"i3"),
        b'd' => matches!(&[c, next], b"[)" | b"i)"),
        b'f' => matches!(&[c, next], b"ph"),
        b'o' => matches!(&[c, next], b"()" | b"[]" | b"{}" | b"<>"),
        b'u' | b'v' => matches!(&[c, next], b"\\/" | b"\\|" | b"|/"),
        b'w' => matches!(&[c, next], b"vv"),
        b'x' => matches!(&[c, next], b")(" | b"}{" | b"][" | b"><"),
        b'0' => matches!(&[c, next], b"()" | b"{}" | b"[]"),
        _ => false,
    };
    if two { 2 } else { 0 }
}

/// Every letter that something in the text looks like, one bit each. The stars that hide things look like
/// an "o", so that one always counts.
fn letters_in(chars: &[u8]) -> u32 {
    let nexts = chars.iter().skip(1).copied().chain([0]);
    chars.iter().zip(nexts).fold(1 << (b'o' - b'a'), |all, (&c, next)| {
        (b'a'..=b'z').filter(|&letter| lookalike(letter, c, next) > 0).fold(all, |all, letter| all | 1 << (letter - b'a'))
    })
}

fn address_lookalike(letter: u8, c: u8, next: u8) -> usize {
    match (letter, c) {
        (b'o', b'(') if next == b')' => 2,
        (b'o', b'0') | (b'c', b'(' | b'<' | b'[') | (b'e', EURO) | (b's', b'$') | (b'l', b'i') => 1,
        _ => (letter == c) as usize,
    }
}

/// How sure it is that a dot or an at sign is before a place: 4 if it is spelled out, 3 if it is there, 2 at
/// the start of the text, 1 after any symbol, 0 if not at all.
fn before(chars: &[u8], spelled: &[u8], at: usize, len: usize, signs: &[u8]) -> u8 {
    if at == 0 {
        return 2;
    }
    let symbols = |s: &[u8], wanted: &[u8]| s[..at].iter().rev().take_while(|&&c| is_symbol(c)).filter(|c| wanted.contains(c)).count();
    certainty(symbols(chars, signs) > 0, symbols(spelled, b"*") >= len, chars[at - 1])
}

/// The same for what is after the place.
fn after(chars: &[u8], spelled: &[u8], at: usize, len: usize, signs: &[u8]) -> u8 {
    if at + 1 == chars.len() {
        return 2;
    }
    let symbols = |s: &[u8], wanted: &[u8]| s[at + 1..].iter().take_while(|&&c| is_symbol(c)).filter(|c| wanted.contains(c)).count();
    certainty(symbols(chars, signs) > 0, symbols(spelled, b"*") >= len, chars[at + 1])
}

fn certainty(there: bool, spelled: bool, neighbour: u8) -> u8 {
    if there {
        3
    } else if spelled {
        4
    } else {
        is_symbol(neighbour) as u8
    }
}

/// Goes back over the dot, if it is spelled out, and then over the word before it.
fn address_start(chars: &[u8], dots: &[u8], mut at: usize, spelled: bool) -> usize {
    let mut skip = |s: &[u8], wanted: &dyn Fn(u8) -> bool| {
        if let Some(last) = s[..at].iter().rposition(|&c| wanted(c)) {
            at = s[..last].iter().rposition(|&c| !wanted(c)).map_or(0, |i| i + 1);
        }
    };
    if spelled {
        skip(dots, &|c| c == b'*');
    }
    skip(chars, &|c| !is_symbol(c));
    at
}

/// Goes on over the slash, if it is spelled out, and then over the word after it.
fn address_end(chars: &[u8], slashes: &[u8], mut at: usize, spelled: bool) -> usize {
    let mut skip = |s: &[u8], wanted: &dyn Fn(u8) -> bool| {
        if let Some(first) = s[at..].iter().position(|&c| wanted(c)) {
            let first = at + first;
            at = s[first..].iter().position(|&c| !wanted(c)).map_or(s.len(), |i| first + i);
        }
    };
    if spelled {
        skip(slashes, &|c| c == b'*');
    }
    skip(chars, &|c| !is_symbol(c));
    at
}

/// The number that the list of exceptions has for a neighbour.
fn neighbour(c: u8) -> i8 {
    match c {
        b'a'..=b'z' => (c - b'a' + 1) as i8,
        b'\'' => 28,
        b'0'..=b'9' => (c - b'0' + 29) as i8,
        _ => 27,
    }
}

fn is_symbol(c: u8) -> bool {
    !c.is_ascii_alphanumeric()
}

/// What may be between the letters of a word without changing it.
fn is_filler(c: u8) -> bool {
    !c.is_ascii_lowercase() || matches!(c, b'v' | b'x' | b'j' | b'q' | b'z')
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    /// Made-up lines against `golden/words.mts` of the renderer's tests.
    #[test]
    fn filters_like_the_reference() {
        const PLAIN: [&str; 11] = ["hello", "cook", "cook's", "Lumbridge", "noobs", "sheet", "selling", "lobsters", "10.2.0", "class", "http"];
        const JOINTS: [&str; 14] = ["", "", " ", " ", ".", "@", "/", " dot ", " (a) ", " slash ", ", ", "-", "\\", "'"];
        let signs: Vec<char> = " .,/\\@()[]{}<>|!:;$^*+#013456789vxjqzypiolaesu'\"-_£€é\n\t".chars().collect();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let Ok(data) = fs::read(root.join(".harness/engine/data/raw/wordenc")) else {
            return eprintln!("skipped: run harness/setup.sh first");
        };
        let filter = WordFilter::load(&JagFile::new(data).unwrap()).unwrap();
        let golden = fs::read_to_string(root.join("crates/render/tests/golden/words.txt")).unwrap();

        let mut s = 289u32;
        let mut pick = move |n: usize| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s as usize % n
        };
        let (mut spent, mut lines, mut starred) = (std::time::Duration::ZERO, 0, 0);
        let mut wrong = Vec::new();
        for (i, want) in golden.lines().enumerate() {
            let mut codes = Vec::new();
            for _ in 0..50 {
                let mut text = String::new();
                for _ in 0..1 + pick(6) {
                    let latin = |w: &[u8]| w.iter().map(|&c| c as char).collect::<String>();
                    match pick(6) {
                        0 => text += &latin(&filter.bad[pick(filter.bad.len())].0.chars),
                        1 => text += &latin(&filter.domains[pick(filter.domains.len())].chars),
                        2 => text += &latin(&filter.endings[pick(filter.endings.len())].1.chars),
                        3 => text += &pick(300).to_string(),
                        4 => text += PLAIN[pick(PLAIN.len())],
                        _ => text.extend([signs[pick(signs.len())], signs[pick(signs.len())]]),
                    }
                    text += JOINTS[pick(JOINTS.len())];
                }
                let mut change = |c: char| match pick(12) {
                    0 => signs[pick(signs.len())],
                    _ if pick(8) == 0 => c.to_uppercase().next().unwrap(),
                    _ => c,
                };
                let text: String = text.chars().map(&mut change).collect();
                let start = std::time::Instant::now();
                let out = filter.filter(&text);
                spent += start.elapsed();
                lines += 1;
                starred += out.contains("**") as usize;
                codes.extend(out.chars().chain(['\n']).flat_map(|c| (c as u32).to_le_bytes()));
            }
            let got = format!("words/{i} {:08x} {}", lc_io::crc32(&codes), codes.len() / 4);
            if got != want {
                wrong.push(format!("want {want}, got {got}"));
            }
        }
        println!("{:?} per line, {starred} of {lines} with stars", spent / lines);
        assert!(wrong.is_empty() && lines == 20_000, "{} wrong, such as {:?}", wrong.len(), wrong.first());
    }
}
