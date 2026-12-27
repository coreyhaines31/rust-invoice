//! Drawing onto PDF pages and writing the finished file. Positions and sizes
//! are hundredths of a point (1/7200 inch), measured from the page's bottom
//! left corner, so layout math stays in integers.

use std::io::Write;

use crate::pdf_text::{text_width, Font};

/// One page's content stream.
#[derive(Debug, Default, Clone)]
pub struct Canvas {
    ops: Vec<u8>,
}

/// Writes `v` hundredths as a PDF number: `12345` is `123.45`, `1200` is `12`.
pub fn push_num(out: &mut Vec<u8>, v: i64) {
    if v < 0 {
        out.push(b'-');
    }
    let v = v.unsigned_abs();
    let _ = write!(out, "{}", v / 100);
    let frac = v % 100;
    if frac != 0 {
        if frac % 10 == 0 {
            let _ = write!(out, ".{}", frac / 10);
        } else {
            let _ = write!(out, ".{frac:02}");
        }
    }
}

/// Writes `text` as a PDF literal string, escaping delimiters and writing
/// bytes outside printable ASCII as octal.
pub fn push_pdf_string(out: &mut Vec<u8>, text: &[u8]) {
    out.push(b'(');
    for &b in text {
        match b {
            b'(' | b')' | b'\\' => out.extend_from_slice(&[b'\\', b]),
            32..=126 => out.push(b),
            _ => out.extend_from_slice(&[b'\\', b'0' + b / 64, b'0' + b / 8 % 8, b'0' + b % 8]),
        }
    }
    out.push(b')');
}

impl Canvas {
    pub fn new() -> Self {
        Self::default()
    }

    /// The content stream drawn so far.
    pub fn ops(&self) -> &[u8] {
        &self.ops
    }

    /// Text with its baseline starting at (`x`, `y`). `gray` is a PDF gray
    /// level such as `"0"` (black) or `"0.4"`.
    #[allow(clippy::too_many_arguments)]
    pub fn text(&mut self, x: i64, y: i64, font: Font, size: u64, gray: &str, text: &[u8]) {
        if text.is_empty() {
            return;
        }
        let f = if font == Font::Bold { "F2" } else { "F1" };
        let _ = write!(self.ops, "BT /{f} {size} Tf {gray} g 1 0 0 1 ");
        push_num(&mut self.ops, x);
        self.ops.push(b' ');
        push_num(&mut self.ops, y);
        self.ops.extend_from_slice(b" Tm ");
        push_pdf_string(&mut self.ops, text);
        self.ops.extend_from_slice(b" Tj ET\n");
    }

    /// Text whose right edge ends at `right`.
    #[allow(clippy::too_many_arguments)]
    pub fn text_right(
        &mut self,
        right: i64,
        y: i64,
        font: Font,
        size: u64,
        gray: &str,
        text: &[u8],
    ) {
        let w = i64::try_from(text_width(text, font, size)).unwrap_or(i64::MAX);
        self.text((right - w).max(0), y, font, size, gray, text);
    }

    /// A horizontal line from `x1` to `x2`.
    pub fn rule(&mut self, x1: i64, x2: i64, y: i64, gray: &str, width: i64) {
        let _ = write!(self.ops, "q {gray} G ");
        push_num(&mut self.ops, width);
        self.ops.extend_from_slice(b" w ");
        push_num(&mut self.ops, x1);
        self.ops.push(b' ');
        push_num(&mut self.ops, y);
        self.ops.extend_from_slice(b" m ");
        push_num(&mut self.ops, x2);
        self.ops.push(b' ');
        push_num(&mut self.ops, y);
        self.ops.extend_from_slice(b" l S Q\n");
    }

    /// A filled rectangle with its bottom left corner at (`x`, `y`).
    pub fn fill_rect(&mut self, x: i64, y: i64, w: i64, h: i64, gray: &str) {
        let _ = write!(self.ops, "q {gray} g ");
        for (i, v) in [x, y, w, h].into_iter().enumerate() {
            if i > 0 {
                self.ops.push(b' ');
            }
            push_num(&mut self.ops, v);
        }
        self.ops.extend_from_slice(b" re f Q\n");
    }
}

fn begin_obj(out: &mut Vec<u8>, offsets: &mut Vec<usize>, num: usize) {
    offsets.push(out.len());
    let _ = writeln!(out, "{num} 0 obj");
}

/// Assembles a PDF 1.4 file from page content streams. Objects 1 to 5 are
/// the catalog, page tree, both fonts and the document info; each page then
/// takes two objects, the page and its content stream. The output depends
/// only on the arguments, so the same invoice always gives the same bytes.
pub fn build_pdf(pages: &[Canvas], width: i64, height: i64, title: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut offsets = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n%");
    // A comment with bytes above 127 tells transfer tools the file is binary.
    out.extend_from_slice(&[0xE2, 0xE3, 0xCF, 0xD3, b'\n']);

    begin_obj(&mut out, &mut offsets, 1);
    out.extend_from_slice(b"<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    begin_obj(&mut out, &mut offsets, 2);
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 6 + 2 * i))
        .collect();
    let _ = write!(
        out,
        "<< /Type /Pages /Kids [{}] /Count {} >>\nendobj\n",
        kids.join(" "),
        pages.len()
    );

    begin_obj(&mut out, &mut offsets, 3);
    out.extend_from_slice(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>\nendobj\n",
    );
    begin_obj(&mut out, &mut offsets, 4);
    out.extend_from_slice(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>\nendobj\n",
    );

    begin_obj(&mut out, &mut offsets, 5);
    out.extend_from_slice(b"<< /Title ");
    push_pdf_string(&mut out, title);
    out.extend_from_slice(b" /Producer (rust-invoice) >>\nendobj\n");

    for (i, page) in pages.iter().enumerate() {
        let page_num = 6 + 2 * i;
        begin_obj(&mut out, &mut offsets, page_num);
        out.extend_from_slice(b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ");
        push_num(&mut out, width);
        out.push(b' ');
        push_num(&mut out, height);
        let _ = write!(
            out,
            "] /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {} 0 R >>\nendobj\n",
            page_num + 1
        );

        begin_obj(&mut out, &mut offsets, page_num + 1);
        let _ = write!(out, "<< /Length {} >>\nstream\n", page.ops.len());
        out.extend_from_slice(&page.ops);
        out.extend_from_slice(b"\nendstream\nendobj\n");
    }

    // Each cross-reference entry is exactly 20 bytes, as the format requires.
    let xref_at = out.len();
    let _ = write!(out, "xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1);
    for off in &offsets {
        let _ = writeln!(out, "{off:010} 00000 n ");
    }
    let _ = write!(
        out,
        "trailer\n<< /Size {} /Root 1 0 R /Info 5 0 R >>\nstartxref\n{xref_at}\n%%EOF\n",
        offsets.len() + 1
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(v: i64) -> String {
        let mut out = Vec::new();
        push_num(&mut out, v);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn numbers_are_written_in_hundredths() {
        assert_eq!(num(12345), "123.45");
        assert_eq!(num(1200), "12");
        assert_eq!(num(705), "7.05");
        assert_eq!(num(750), "7.5");
        assert_eq!(num(0), "0");
        assert_eq!(num(-250), "-2.5");
    }

    #[test]
    fn strings_are_escaped_for_pdf() {
        let mut out = Vec::new();
        push_pdf_string(&mut out, &[b'(', b')', b'\\', 0xFC, b'\n', b'a']);
        assert_eq!(out, b"(\\(\\)\\\\\\374\\012a)");
    }

    #[test]
    fn drawing_operators_are_written_in_order() {
        let mut c = Canvas::new();
        c.text(5400, 72000, Font::Bold, 10, "0.1", b"Hi");
        c.text(0, 0, Font::Regular, 10, "0", b"");
        c.text_right(10000, 500, Font::Regular, 10, "0.4", b"Hi");
        c.rule(100, 200, 300, "0.85", 50);
        c.fill_rect(1, 2, 3, 4, "0.93");
        assert_eq!(
            String::from_utf8(c.ops().to_vec()).unwrap(),
            "BT /F2 10 Tf 0.1 g 1 0 0 1 54 720 Tm (Hi) Tj ET\n\
             BT /F1 10 Tf 0.4 g 1 0 0 1 90.56 5 Tm (Hi) Tj ET\n\
             q 0.85 G 0.5 w 1 3 m 2 3 l S Q\n\
             q 0.93 g 0.01 0.02 0.03 0.04 re f Q\n"
        );
    }

    #[test]
    fn the_file_has_a_header_trailer_and_page_objects() {
        let pdf = build_pdf(&[Canvas::new(), Canvas::new()], 61200, 79200, b"T");
        let text = String::from_utf8_lossy(&pdf);
        assert!(pdf.starts_with(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        assert!(text.contains("/Kids [6 0 R 8 0 R] /Count 2"));
        assert!(text.contains("/MediaBox [0 0 612 792]"));
        assert!(text.contains("<< /Title (T) /Producer (rust-invoice) >>"));
        assert!(text.contains("trailer\n<< /Size 10 /Root 1 0 R /Info 5 0 R >>"));
    }
}
