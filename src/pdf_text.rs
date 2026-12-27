//! Text for the PDF's two built-in fonts, Helvetica and Helvetica-Bold.
//! These are among the 14 standard fonts every PDF reader has, so the file
//! embeds no font. Text is encoded as WinAnsi (Windows-1252), which covers
//! English and most Western European text; other characters print as `?`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Font {
    Regular,
    Bold,
}

/// Advance widths in 1/1000 em for bytes 32 to 126, from Adobe's Helvetica AFM.
#[rustfmt::skip]
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778,
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556,
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

/// The same for Helvetica-Bold.
#[rustfmt::skip]
const HELVETICA_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611,
    975, 722, 722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, 722, 778,
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 333, 278, 333, 584, 556,
    333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556, 278, 889, 611, 611,
    611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
];

/// Unicode code points that WinAnsi places in 0x80 to 0x9F, paired with their byte.
#[rustfmt::skip]
const WINANSI_EXTRA: [(char, u8); 27] = [
    ('\u{20AC}', 0x80), ('\u{201A}', 0x82), ('\u{0192}', 0x83), ('\u{201E}', 0x84),
    ('\u{2026}', 0x85), ('\u{2020}', 0x86), ('\u{2021}', 0x87), ('\u{02C6}', 0x88),
    ('\u{2030}', 0x89), ('\u{0160}', 0x8A), ('\u{2039}', 0x8B), ('\u{0152}', 0x8C),
    ('\u{017D}', 0x8E), ('\u{2018}', 0x91), ('\u{2019}', 0x92), ('\u{201C}', 0x93),
    ('\u{201D}', 0x94), ('\u{2022}', 0x95), ('\u{2013}', 0x96), ('\u{2014}', 0x97),
    ('\u{02DC}', 0x98), ('\u{2122}', 0x99), ('\u{0161}', 0x9A), ('\u{203A}', 0x9B),
    ('\u{0153}', 0x9C), ('\u{017E}', 0x9E), ('\u{0178}', 0x9F),
];

/// Encodes UTF-8 text as WinAnsi bytes. Line breaks stay `\n`, tabs become
/// spaces, carriage returns are dropped and anything WinAnsi lacks becomes `?`.
pub fn encode_winansi(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\n' => out.push(b'\n'),
            '\t' => out.push(b' '),
            '\r' => {}
            ' '..='~' | '\u{A0}'..='\u{FF}' => out.push(c as u8),
            _ => out.push(
                WINANSI_EXTRA
                    .iter()
                    .find(|p| p.0 == c)
                    .map_or(b'?', |p| p.1),
            ),
        }
    }
    out
}

/// Width of one WinAnsi byte in 1/1000 em. Bytes outside ASCII use an
/// estimate close to the accented letters they mostly are.
pub fn glyph_width(b: u8, font: Font) -> u64 {
    if (32..=126).contains(&b) {
        let i = usize::from(b - 32);
        let table = if font == Font::Bold {
            &HELVETICA_BOLD
        } else {
            &HELVETICA
        };
        return u64::from(table[i]);
    }
    if (0xC0..=0xDE).contains(&b) {
        return 722;
    }
    if font == Font::Bold {
        611
    } else {
        556
    }
}

/// Width of `text` at `size` points, in hundredths of a point.
pub fn text_width(text: &[u8], font: Font, size: u64) -> u64 {
    let units: u64 = text.iter().map(|&b| glyph_width(b, font)).sum();
    units * size / 10
}

/// Breaks `text` into lines no wider than `max_width` (hundredths of a point).
/// It breaks at spaces and at `\n`, and splits a word only when the word alone
/// is too wide. Empty paragraphs give empty lines, so blank lines are kept.
pub fn wrap(text: &[u8], font: Font, size: u64, max_width: u64) -> Vec<Vec<u8>> {
    let mut lines = Vec::new();
    for para in text.split(|&b| b == b'\n') {
        wrap_paragraph(para, font, size, max_width, &mut lines);
    }
    lines
}

fn wrap_paragraph(para: &[u8], font: Font, size: u64, max_width: u64, lines: &mut Vec<Vec<u8>>) {
    let mut line: Vec<u8> = Vec::new();
    for word in para.split(|&b| b == b' ').filter(|w| !w.is_empty()) {
        let mut candidate = line.clone();
        if !candidate.is_empty() {
            candidate.push(b' ');
        }
        candidate.extend_from_slice(word);
        if text_width(&candidate, font, size) <= max_width {
            line = candidate;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        if text_width(word, font, size) <= max_width {
            line.extend_from_slice(word);
            continue;
        }
        for &b in word {
            line.push(b);
            if line.len() > 1 && text_width(&line, font, size) > max_width {
                line.pop();
                lines.push(std::mem::replace(&mut line, vec![b]));
            }
        }
    }
    lines.push(line);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_encoded_as_winansi() {
        let enc = encode_winansi("Müller € “ok” 日");
        assert_eq!(
            enc,
            [77, 0xFC, 108, 108, 101, 114, 32, 0x80, 32, 0x93, 111, 107, 0x94, 32, 63]
        );
        assert_eq!(encode_winansi("a\r\nb\tc"), b"a\nb c");
        assert_eq!(
            encode_winansi("Œuvre — 😀"),
            [0x8C, b'u', b'v', b'r', b'e', b' ', 0x97, b' ', b'?']
        );
    }

    #[test]
    fn wrapped_lines_fit_their_width_and_keep_every_word() {
        let text = b"one two three four five six seven eight nine ten eleven twelve";
        let max = 6000;
        let lines = wrap(text, Font::Regular, 10, max);
        assert!(lines.len() > 1);
        for line in &lines {
            assert!(text_width(line, Font::Regular, 10) <= max);
        }
        assert_eq!(lines.join(&b' '), text);
        // A word wider than the column is split rather than overflowing.
        let long = wrap(b"Supercalifragilisticexpialidocious", Font::Bold, 10, 5000);
        assert!(long.len() > 1);
        for line in &long {
            assert!(text_width(line, Font::Bold, 10) <= 5000);
        }
        assert_eq!(long.concat(), b"Supercalifragilisticexpialidocious");
        // Line breaks in the input start new lines, and blank lines are kept.
        assert_eq!(wrap(b"a\nb", Font::Regular, 10, max).len(), 2);
        assert_eq!(
            wrap(b"a\n\nb", Font::Regular, 10, max),
            [b"a".to_vec(), vec![], b"b".to_vec()]
        );
        // Runs of spaces collapse to one.
        assert_eq!(wrap(b"a   b", Font::Regular, 10, max), [b"a b".to_vec()]);
    }

    #[test]
    fn widths_come_from_the_helvetica_metrics() {
        // "Hi" is H (722) + i (222) at 10 pt: 9.44 pt.
        assert_eq!(text_width(b"Hi", Font::Regular, 10), 944);
        // Bold H (722) + i (278): 10 pt.
        assert_eq!(text_width(b"Hi", Font::Bold, 10), 1000);
        assert_eq!(glyph_width(0xC9, Font::Regular), 722);
        assert_eq!(glyph_width(0xE9, Font::Regular), 556);
        assert_eq!(glyph_width(0xE9, Font::Bold), 611);
    }
}
