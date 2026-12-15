//! Showing search hits: the part of a message around what was found.

/// Characters of context kept on each side of the match.
const AROUND: usize = 40;

/// Shortest and longest query the search accepts, in characters.
pub const MIN_QUERY: usize = 2;
pub const MAX_QUERY: usize = 200;

/// A piece of a message around the first match, and where the match sits
/// in it. Positions count UTF-16 code units, as JavaScript strings do.
#[derive(Debug, PartialEq, Eq)]
pub struct Snippet {
    pub text: String,
    pub start: usize,
    pub len: usize,
}

/// The query as the search uses it, or `None` when it is too short or too
/// long to search for.
pub fn query(q: &str) -> Option<&str> {
    let q = q.trim();
    let n = q.chars().count();
    (MIN_QUERY..=MAX_QUERY).contains(&n).then_some(q)
}

/// Where `needle` first appears in `body`, as byte offsets, matching the
/// database: ASCII letters in either case, everything else exactly. ASCII
/// lowering keeps every byte offset, so they are valid in `body` too.
fn find(body: &str, needle: &str) -> Option<(usize, usize)> {
    let at = body
        .to_ascii_lowercase()
        .find(&needle.to_ascii_lowercase())?;
    Some((at, at + needle.len()))
}

/// Thai marks drawn above or below the letter before them (vowels, tone
/// marks and the like). A cut must not separate them from that letter.
fn is_combining(c: char) -> bool {
    matches!(c, '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}')
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Up to [`AROUND`] characters either side of the first match, with `…`
/// where the message goes on, and line breaks shown as spaces. `None` when
/// the message does not contain `needle`.
pub fn snippet(body: &str, needle: &str) -> Option<Snippet> {
    let (m0, m1) = find(body, needle)?;

    // Step back AROUND characters, then further while on a combining mark.
    let mut from = m0;
    let mut back = body[..m0].char_indices().rev();
    for _ in 0..AROUND {
        match back.next() {
            Some((i, _)) => from = i,
            None => break,
        }
    }
    while let Some(c) = body[from..].chars().next() {
        if from == 0 || !is_combining(c) {
            break;
        }
        from = body[..from]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
    }

    // Step forward AROUND characters, then past any marks on the last one.
    let mut to = m1;
    let mut ahead = body[m1..].chars();
    for _ in 0..AROUND {
        match ahead.next() {
            Some(c) => to += c.len_utf8(),
            None => break,
        }
    }
    for c in body[to..].chars() {
        if !is_combining(c) {
            break;
        }
        to += c.len_utf8();
    }

    let head = if from > 0 { "…" } else { "" };
    let tail = if to < body.len() { "…" } else { "" };
    let text = format!("{head}{}{tail}", &body[from..to]).replace(['\r', '\n'], " ");
    Some(Snippet {
        start: utf16_len(head) + utf16_len(&body[from..m0]),
        len: utf16_len(&body[m0..m1]),
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The matched part, read back through the UTF-16 positions.
    fn marked(s: &Snippet) -> String {
        let u: Vec<u16> = s.text.encode_utf16().collect();
        String::from_utf16(&u[s.start..s.start + s.len]).unwrap()
    }

    #[test]
    fn short_messages_come_back_whole() {
        let s = snippet("ใบสั่งซื้อ PO-2027-0412 อนุมัติแล้ว", "po-2027").unwrap();
        assert_eq!(s.text, "ใบสั่งซื้อ PO-2027-0412 อนุมัติแล้ว");
        assert_eq!(marked(&s), "PO-2027");
    }

    #[test]
    fn long_messages_are_cut_around_the_match() {
        let body = format!("{}คำค้น{}", "ก".repeat(100), "ข".repeat(100));
        let s = snippet(&body, "คำค้น").unwrap();
        assert_eq!(
            s.text,
            format!("…{}คำค้น{}…", "ก".repeat(40), "ข".repeat(40))
        );
        assert_eq!(marked(&s), "คำค้น");
    }

    #[test]
    fn a_cut_never_splits_a_thai_letter_from_its_marks() {
        // Each "กี่" is a letter with a vowel and a tone mark on it.
        let body = format!("{}คำค้น{}", "กี่".repeat(30), "ที่".repeat(30));
        let s = snippet(&body, "คำค้น").unwrap();
        let inner = s.text.trim_start_matches('…').trim_end_matches('…');
        assert!(inner.starts_with('ก'), "{inner}");
        assert!(inner.ends_with('่'), "{inner}");
        assert_eq!(marked(&s), "คำค้น");
    }

    #[test]
    fn positions_count_utf16_units() {
        // The emoji takes two UTF-16 units and four bytes.
        let s = snippet("🎉 ประชุมบ่ายสอง", "บ่าย").unwrap();
        assert_eq!(s.start, 2 + 1 + "ประชุม".chars().count());
        assert_eq!(marked(&s), "บ่าย");
    }

    #[test]
    fn line_breaks_become_spaces() {
        let s = snippet("บรรทัดแรก\r\nลิงก์ https://x.test", "ลิงก์").unwrap();
        assert_eq!(s.text, "บรรทัดแรก  ลิงก์ https://x.test");
        assert_eq!(marked(&s), "ลิงก์");
    }

    #[test]
    fn matching_follows_the_database() {
        assert!(snippet("Invoice", "INVOICE").is_some());
        assert!(snippet("100% แน่นอน", "100%").is_some());
        assert!(snippet("1000", "100%").is_none());
    }

    #[test]
    fn queries_must_be_between_2_and_200_characters() {
        assert_eq!(query("  ก "), None);
        assert_eq!(query(" กข "), Some("กข"));
        assert!(query(&"ก".repeat(200)).is_some());
        assert!(query(&"ก".repeat(201)).is_none());
    }
}
