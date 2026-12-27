//! Lays an invoice out on pages. Long item lists and notes continue on new
//! pages, which repeat the table header, and every page gets a footer with
//! the invoice number and "Page x of n".

use crate::model::{Invoice, Line, PageSize, Party};
use crate::money::{
    currency_digits, format_fixed, format_money, format_trimmed, QTY_DIGITS, RATE_DIGITS,
};
use crate::pdf_file::{build_pdf, Canvas};
use crate::pdf_text::{encode_winansi, text_width, wrap, Font};

const MARGIN: i64 = 5400;
const FOOTER_Y: i64 = 3000;
const BOTTOM: i64 = 7000;
const ROW_LINE: i64 = 1300;
const ROW_PAD: i64 = 1100;
const BODY: u64 = 10;
const SMALL: u64 = 9;
const INK: &str = "0.1";
const MUTED: &str = "0.4";

#[derive(Debug, Clone, Copy)]
struct Page {
    width: i64,
    height: i64,
}

fn page_dims(size: PageSize) -> Page {
    match size {
        PageSize::Letter => Page {
            width: 61200,
            height: 79200,
        },
        PageSize::A4 => Page {
            width: 59528,
            height: 84189,
        },
    }
}

/// Column positions shared by the table and the totals block.
#[derive(Debug, Clone, Copy)]
struct Columns {
    left: i64,
    right: i64,
    desc_x: i64,
    desc_width: u64,
    qty_r: i64,
    unit_r: i64,
    amount_r: i64,
}

fn columns(p: Page) -> Columns {
    let left = MARGIN;
    let right = p.width - MARGIN;
    let amount_r = right - 600;
    let unit_r = amount_r - 9600;
    let qty_r = unit_r - 9600;
    let desc_x = left + 600;
    let desc_width = (qty_r - 5600 - desc_x) as u64;
    Columns {
        left,
        right,
        desc_x,
        desc_width,
        qty_r,
        unit_r,
        amount_r,
    }
}

/// Line height in hundredths of a point for a font size in points.
fn pts(size: u64) -> i64 {
    size as i64 * 100
}

/// The pages written so far and the vertical position on the last one.
struct Layout {
    pages: Vec<Canvas>,
    y: i64,
    page: Page,
    cols: Columns,
    number: Vec<u8>,
}

impl Layout {
    fn top(&self) -> i64 {
        self.page.height - MARGIN
    }

    fn last(&mut self) -> &mut Canvas {
        self.pages.last_mut().expect("a layout always has a page")
    }

    fn draw_table_header(&mut self) {
        let c = self.cols;
        let y = self.y;
        let page = self.last();
        page.fill_rect(c.left, y - 2000, c.right - c.left, 2000, "0.93");
        let base = y - 1350;
        page.text(c.desc_x, base, Font::Bold, SMALL, INK, b"Description");
        page.text_right(c.qty_r, base, Font::Bold, SMALL, INK, b"Qty");
        page.text_right(c.unit_r, base, Font::Bold, SMALL, INK, b"Unit price");
        page.text_right(c.amount_r, base, Font::Bold, SMALL, INK, b"Amount");
        self.y = y - 2000;
    }

    /// Starts a continuation page with a short heading.
    fn new_page(&mut self) {
        self.pages.push(Canvas::new());
        let top = self.top();
        let mut heading = b"Invoice ".to_vec();
        heading.extend_from_slice(&self.number);
        heading.extend_from_slice(b" (continued)");
        let left = self.cols.left;
        self.last()
            .text(left, top - 1000, Font::Bold, BODY, INK, &heading);
        self.y = top - 2600;
    }

    /// Makes room for `h` more height, starting a new page when it doesn't fit.
    fn ensure_room(&mut self, h: i64, table: bool) {
        if self.y >= BOTTOM + h {
            return;
        }
        self.new_page();
        if table {
            self.draw_table_header();
        }
    }

    fn draw_header(&mut self, inv: &Invoice) {
        let c = self.cols;
        let top = self.top();
        let half = ((c.right - c.left) / 2 - 1000) as u64;
        let page = self.last();
        page.text_right(c.right, top - 2000, Font::Bold, 24, INK, b"INVOICE");
        let rows = [
            ("Invoice number", &inv.number),
            ("Issue date", &inv.issue_date),
            ("Due date", &inv.due_date),
        ];
        let mut y = top - 3800;
        for (label, value) in rows {
            let value = encode_winansi(value);
            let vw = text_width(&value, Font::Bold, BODY) as i64;
            page.text_right(c.right, y, Font::Bold, BODY, INK, &value);
            page.text_right(
                c.right - vw - 1000,
                y,
                Font::Regular,
                BODY,
                MUTED,
                label.as_bytes(),
            );
            y -= 1500;
        }
        let seller_bottom = draw_party(page, c.left, top - 1400, half, 14, &inv.seller);
        let y = seller_bottom.min(y) - 1800;
        page.text(c.left, y, Font::Bold, 8, MUTED, b"BILL TO");
        let after_buyer = draw_party(page, c.left, y - 1500, half, 11, &inv.buyer);
        self.y = after_buyer - 1600;
    }

    fn draw_line(&mut self, line: &Line, digits: u32) {
        let c = self.cols;
        let desc = wrap(
            &encode_winansi(&line.description),
            Font::Regular,
            BODY,
            c.desc_width,
        );
        let h = desc.len() as i64 * ROW_LINE + ROW_PAD;
        self.ensure_room(h, true);
        let y = self.y;
        let page = self.last();
        let base = y - 1500;
        for (i, text) in desc.iter().enumerate() {
            page.text(
                c.desc_x,
                base - i as i64 * ROW_LINE,
                Font::Regular,
                BODY,
                INK,
                text,
            );
        }
        let qty = format_trimmed(line.quantity, QTY_DIGITS);
        let unit = format_fixed(line.unit_price, digits);
        let amount = format_fixed(line.amount, digits);
        page.text_right(c.qty_r, base, Font::Regular, BODY, INK, qty.as_bytes());
        page.text_right(c.unit_r, base, Font::Regular, BODY, INK, unit.as_bytes());
        page.text_right(
            c.amount_r,
            base,
            Font::Regular,
            BODY,
            INK,
            amount.as_bytes(),
        );
        page.rule(c.left, c.right, y - h, "0.85", 50);
        self.y = y - h;
    }

    fn draw_totals(&mut self, inv: &Invoice) {
        let c = self.cols;
        let rows = if inv.tax.is_some() { 3 } else { 2 };
        self.ensure_room(rows * 1700 + 1600, false);
        let label_x = c.unit_r - 9000;
        let mut y = self.y - 1700;
        let page = self.last();
        let money = |v| format_money(v, &inv.currency);
        page.text(label_x, y, Font::Regular, BODY, MUTED, b"Subtotal");
        page.text_right(
            c.amount_r,
            y,
            Font::Regular,
            BODY,
            INK,
            money(inv.subtotal).as_bytes(),
        );
        if let Some(t) = &inv.tax {
            y -= 1600;
            let label = format!("{} ({}%)", t.label, format_trimmed(t.rate, RATE_DIGITS));
            page.text(
                label_x,
                y,
                Font::Regular,
                BODY,
                MUTED,
                &encode_winansi(&label),
            );
            page.text_right(
                c.amount_r,
                y,
                Font::Regular,
                BODY,
                INK,
                money(inv.tax_amount).as_bytes(),
            );
        }
        y -= 1000;
        page.rule(label_x, c.right, y, "0.1", 100);
        y -= 1700;
        page.text(label_x, y, Font::Bold, 12, INK, b"Total due");
        page.text_right(
            c.amount_r,
            y,
            Font::Bold,
            12,
            INK,
            money(inv.total).as_bytes(),
        );
        self.y = y - 1200;
    }

    fn draw_notes(&mut self, notes: &str) {
        if notes.is_empty() {
            return;
        }
        let c = self.cols;
        // Keep the heading with at least the first line of the notes.
        self.ensure_room(1600 + 1400 + ROW_LINE, false);
        self.y -= 1600;
        let y = self.y;
        self.last()
            .text(c.left, y, Font::Bold, SMALL, MUTED, b"NOTES");
        self.y -= 1400;
        for line in wrap(
            &encode_winansi(notes),
            Font::Regular,
            BODY,
            (c.right - c.left) as u64,
        ) {
            self.ensure_room(ROW_LINE, false);
            let y = self.y;
            self.last().text(c.left, y, Font::Regular, BODY, INK, &line);
            self.y -= ROW_LINE;
        }
    }

    fn draw_footers(&mut self) {
        let n = self.pages.len();
        let c = self.cols;
        let mut label = b"Invoice ".to_vec();
        label.extend_from_slice(&self.number);
        for (i, page) in self.pages.iter_mut().enumerate() {
            page.text(c.left, FOOTER_Y, Font::Regular, 8, MUTED, &label);
            let count = format!("Page {} of {n}", i + 1);
            page.text_right(c.right, FOOTER_Y, Font::Regular, 8, MUTED, count.as_bytes());
        }
    }
}

/// Draws a party's name and lines at `x`, returning the y below them.
fn draw_party(c: &mut Canvas, x: i64, top: i64, width: u64, name_size: u64, p: &Party) -> i64 {
    let mut y = top;
    for line in wrap(&encode_winansi(&p.name), Font::Bold, name_size, width) {
        c.text(x, y, Font::Bold, name_size, INK, &line);
        y -= pts(name_size) + 300;
    }
    for raw in &p.lines {
        for line in wrap(&encode_winansi(raw), Font::Regular, SMALL, width) {
            c.text(x, y, Font::Regular, SMALL, MUTED, &line);
            y -= 1250;
        }
    }
    y
}

/// Renders a validated invoice as the bytes of a PDF file.
pub fn render_pdf(inv: &Invoice) -> Vec<u8> {
    let page = page_dims(inv.page_size);
    let mut l = Layout {
        pages: vec![Canvas::new()],
        y: 0,
        page,
        cols: columns(page),
        number: encode_winansi(&inv.number),
    };
    l.y = l.top();
    l.draw_header(inv);
    l.draw_table_header();
    let digits = currency_digits(&inv.currency);
    for line in &inv.lines {
        l.draw_line(line, digits);
    }
    l.draw_totals(inv);
    l.draw_notes(&inv.notes);
    l.draw_footers();
    let mut title = b"Invoice ".to_vec();
    title.extend_from_slice(&l.number);
    build_pdf(&l.pages, page.width, page.height, &title)
}
