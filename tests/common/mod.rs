//! A small, strict PDF reader for tests. It follows `startxref` to the
//! cross-reference table, checks that every entry is the offset of its
//! object, walks the page tree from the catalog, checks each content stream's
//! `/Length`, and pulls the text out of `Tj` operators. Any structural
//! problem is an `Err` naming what is wrong.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

pub struct Readback {
    /// Each page's text, one shown string per line.
    pub pages: Vec<String>,
    /// How many xref entries were checked against their objects.
    pub objects: usize,
}

impl Readback {
    pub fn text(&self) -> String {
        self.pages.join("\n")
    }
}

pub fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name)
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from > hay.len() || needle.len() > hay.len() - from {
        return None;
    }
    (from..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle)
}

fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    (0..=hay.len().checked_sub(needle.len())?)
        .rev()
        .find(|&i| &hay[i..i + needle.len()] == needle)
}

fn read_uint(data: &[u8], at: usize) -> Result<(usize, usize), String> {
    let mut i = at;
    let mut v = 0usize;
    while i < data.len() && data[i].is_ascii_digit() {
        v = v * 10 + usize::from(data[i] - b'0');
        i += 1;
    }
    if i == at {
        return Err(format!("expected a number at byte {at}"));
    }
    Ok((v, i))
}

/// The reference after `key` in a dictionary, such as `/Pages 2 0 R`.
fn get_ref(dict: &str, key: &str) -> Result<usize, String> {
    let at = dict
        .find(&format!("{key} "))
        .ok_or(format!("no {key} in {dict}"))?;
    let rest = &dict[at + key.len() + 1..];
    let mut parts = rest.split_whitespace();
    let num = parts
        .next()
        .and_then(|n| n.parse().ok())
        .ok_or(format!("bad {key}"))?;
    if parts.next() != Some("0") || !parts.next().is_some_and(|r| r.starts_with('R')) {
        return Err(format!("{key} is not an indirect reference"));
    }
    Ok(num)
}

struct Doc<'a> {
    data: &'a [u8],
    offsets: Vec<usize>,
}

impl<'a> Doc<'a> {
    /// The bytes between `N 0 obj\n` and `endobj`.
    fn object(&self, n: usize) -> Result<&'a [u8], String> {
        let off = *self
            .offsets
            .get(n.wrapping_sub(1))
            .ok_or(format!("object {n} not in xref"))?;
        let head = format!("{n} 0 obj\n");
        if !self.data[off..].starts_with(head.as_bytes()) {
            return Err(format!("xref offset {off} is not object {n}"));
        }
        let start = off + head.len();
        let end = find(self.data, b"endobj", start).ok_or(format!("object {n} has no endobj"))?;
        Ok(&self.data[start..end])
    }

    fn dict(&self, n: usize) -> Result<String, String> {
        let body = self.object(n)?;
        let end = find(body, b">>\n", 0).map_or(body.len(), |e| e + 2);
        Ok(String::from_utf8_lossy(&body[..end]).into_owned())
    }

    fn stream(&self, n: usize) -> Result<&'a [u8], String> {
        let body = self.object(n)?;
        let dict = String::from_utf8_lossy(body);
        let len_at = dict.find("/Length ").ok_or("stream has no /Length")?;
        let (len, _) = read_uint(body, len_at + 8)?;
        let start = find(body, b"stream\n", 0).ok_or("no stream keyword")? + 7;
        let end = start + len;
        if !body
            .get(end..)
            .is_some_and(|r| r.starts_with(b"\nendstream\n"))
        {
            return Err(format!(
                "object {n}: /Length {len} does not end at endstream"
            ));
        }
        Ok(&body[start..end])
    }
}

pub fn read_back(data: &[u8]) -> Result<Readback, String> {
    if !data.starts_with(b"%PDF-1.4\n") {
        return Err("missing %PDF-1.4 header".into());
    }
    if !data.ends_with(b"%%EOF\n") {
        return Err("missing %%EOF".into());
    }
    let sx = rfind(data, b"startxref\n").ok_or("no startxref")?;
    let (xref_at, _) = read_uint(data, sx + 10)?;
    if !data
        .get(xref_at..)
        .is_some_and(|r| r.starts_with(b"xref\n0 "))
    {
        return Err(format!(
            "startxref {xref_at} does not point at the xref table"
        ));
    }
    let (count, after) = read_uint(data, xref_at + 7)?;
    if data.get(after) != Some(&b'\n') {
        return Err("bad xref subsection header".into());
    }
    let first = after + 1;
    if data.get(first..first + 20) != Some(b"0000000000 65535 f \n") {
        return Err("bad free entry".into());
    }
    let mut offsets = Vec::new();
    for n in 1..count {
        let e = first + n * 20;
        let entry = data.get(e..e + 20).ok_or("xref table is cut short")?;
        if &entry[10..] != b" 00000 n \n" {
            return Err(format!("xref entry {n} is not 20 bytes in the usual form"));
        }
        offsets.push(read_uint(entry, 0)?.0);
    }
    let trailer_at = first + count * 20;
    if !data[trailer_at..].starts_with(b"trailer\n") {
        return Err("no trailer after the xref table".into());
    }
    let trailer = String::from_utf8_lossy(&data[trailer_at..sx]).into_owned();
    if !trailer.contains(&format!("/Size {count} ")) {
        return Err("trailer /Size does not match the xref table".into());
    }
    let doc = Doc { data, offsets };
    for n in 1..count {
        doc.object(n)?;
    }

    let catalog = doc.dict(get_ref(&trailer, "/Root")?)?;
    if !catalog.contains("/Type /Catalog") {
        return Err("root is not a catalog".into());
    }
    let tree = doc.dict(get_ref(&catalog, "/Pages")?)?;
    let kids_at = tree.find("/Kids [").ok_or("page tree has no /Kids")? + 7;
    let kids_end = kids_at + tree[kids_at..].find(']').ok_or("unterminated /Kids")?;
    let kid_nums: Vec<usize> = tree[kids_at..kids_end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .chunks(3)
        .map(|c| c[0].parse().map_err(|_| "bad kid".to_string()))
        .collect::<Result<_, _>>()?;
    if !tree.contains(&format!("/Count {} ", kid_nums.len())) {
        return Err("page tree /Count does not match /Kids".into());
    }
    let mut pages = Vec::new();
    for kid in kid_nums {
        let page = doc.dict(kid)?;
        if !page.contains("/Type /Page ") || !page.contains("/MediaBox [0 0 ") {
            return Err(format!("object {kid} is not a page"));
        }
        pages.push(page_text(doc.stream(get_ref(&page, "/Contents")?)?)?);
    }
    Ok(Readback {
        pages,
        objects: count - 1,
    })
}

/// WinAnsi to Unicode, for the bytes this tool writes.
fn decode_winansi(bytes: &[u8]) -> String {
    const EXTRA: [(u8, char); 5] = [
        (0x80, '€'),
        (0x91, '‘'),
        (0x92, '’'),
        (0x93, '“'),
        (0x94, '”'),
    ];
    bytes
        .iter()
        .map(|&b| {
            EXTRA
                .iter()
                .find(|e| e.0 == b)
                .map_or(char::from(b), |e| e.1)
        })
        .collect()
}

/// The strings shown by `Tj`, one per line, checking that every text object
/// in the stream is balanced.
fn page_text(ops: &[u8]) -> Result<String, String> {
    let mut lines = Vec::new();
    let mut i = 0;
    let mut in_text = false;
    while i < ops.len() {
        match ops[i] {
            b'(' => {
                let mut s = Vec::new();
                i += 1;
                loop {
                    match *ops.get(i).ok_or("unterminated string")? {
                        b')' => break,
                        b'\\' => {
                            i += 1;
                            let e = *ops.get(i).ok_or("bad escape")?;
                            if e.is_ascii_digit() {
                                let oct = std::str::from_utf8(&ops[i..i + 3])
                                    .map_err(|e| e.to_string())?;
                                s.push(u8::from_str_radix(oct, 8).map_err(|e| e.to_string())?);
                                i += 2;
                            } else {
                                s.push(e);
                            }
                        }
                        b => s.push(b),
                    }
                    i += 1;
                }
                if !ops[i + 1..].starts_with(b" Tj") {
                    return Err("string not shown with Tj".into());
                }
                if !in_text {
                    return Err("Tj outside BT/ET".into());
                }
                lines.push(decode_winansi(&s));
            }
            b'B' if ops[i..].starts_with(b"BT ") => {
                if in_text {
                    return Err("nested BT".into());
                }
                in_text = true;
            }
            b'E' if ops[i..].starts_with(b"ET\n") => {
                if !in_text {
                    return Err("ET without BT".into());
                }
                in_text = false;
            }
            _ => {}
        }
        i += 1;
    }
    if in_text {
        return Err("BT without ET".into());
    }
    Ok(lines.join("\n"))
}
