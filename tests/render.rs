//! Renders the fixtures and reads every PDF back with the strict reader in
//! `common`, which fails on a broken header, xref table, page tree or content
//! stream.

mod common;

use common::{fixture, read_back, Readback};
use invoice::{parse_invoice, render_pdf};

fn render(name: &str) -> Vec<u8> {
    let src = std::fs::read(fixture(name)).unwrap();
    render_pdf(&parse_invoice(&src).unwrap())
}

fn render_json(src: &str) -> Vec<u8> {
    render_pdf(&parse_invoice(src.as_bytes()).unwrap())
}

fn read(data: &[u8]) -> Readback {
    read_back(data).unwrap_or_else(|e| panic!("bad PDF: {e}"))
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn a_basic_invoice_renders_as_a_valid_one_page_pdf_with_its_totals() {
    let data = render("basic.json");
    assert!(data.starts_with(b"%PDF-1.4\n"));
    assert!(data.ends_with(b"%%EOF\n"));
    let r = read(&data);
    assert_eq!(r.pages.len(), 1);
    let text = r.text();
    for want in [
        "INVOICE",
        "INV-1001",
        "2026-12-01",
        "2026-12-31",
        "Northwind Studio LLC",
        "Tax ID: 12-3456789",
        "BILL TO",
        "Contoso Coffee Co.",
        "Portland, OR 97201",
        "Hosting (monthly)",
        "7.5",
        "239.88",
        "1,125.00",
        "USD 3,864.88",
        "Sales tax (8.25%)",
        "USD 318.85",
        "USD 4,183.73",
        "NOTES",
        "Thank you for your business!",
        "Page 1 of 1",
    ] {
        assert!(text.contains(want), "missing {want:?} in\n{text}");
    }
    // Parentheses in text are escaped in the content stream.
    assert!(contains(&data, "(Hosting \\(monthly\\)) Tj"));
}

#[test]
fn every_xref_entry_points_at_its_object() {
    // Catalog, pages, two fonts, info, one page and its contents.
    assert_eq!(read(&render("basic.json")).objects, 7);
    let many = read(&render("many_items.json"));
    assert_eq!(many.objects, 5 + 2 * many.pages.len());
}

#[test]
fn long_item_lists_continue_on_more_pages() {
    let r = read(&render("many_items.json"));
    let n = r.pages.len();
    assert_eq!(n, 4);
    let text = r.text();
    for want in [
        format!("Page 1 of {n}"),
        format!("Page {n} of {n}"),
        "Invoice INV-LONG-60 (continued)".to_string(),
        "Line item 1".to_string(),
        "Line item 59".to_string(),
        "Line item 60".to_string(),
        "USD 600.00".to_string(),
        "USD 630.00".to_string(),
    ] {
        assert!(text.contains(&want), "missing {want:?}");
    }
    // Every page has a footer and every continuation page repeats the table header.
    for (i, page) in r.pages.iter().enumerate() {
        assert!(page.contains(&format!("Page {} of {n}", i + 1)));
        assert!(page.contains("Invoice INV-LONG-60"));
        if i > 0 {
            assert!(page.contains("Invoice INV-LONG-60 (continued)"));
        }
    }
    assert!(r.pages[1].contains("Description\nQty\nUnit price\nAmount"));
    // The long description wraps onto more than one line.
    assert!(text.contains("Line item 10 with a much longer description"));
    assert!(!text.contains("Line item 10 with a much longer description that has to wrap onto more than one line inside the description column of the table"));
}

#[test]
fn the_notes_heading_stays_on_the_page_with_the_notes() {
    let r = read(&render("many_items.json"));
    let with_heading: Vec<_> = r.pages.iter().filter(|p| p.contains("NOTES")).collect();
    assert_eq!(with_heading.len(), 1);
    assert!(with_heading[0].contains("Sixty items"));
}

#[test]
fn zero_decimal_currencies_and_missing_tax_print_correctly() {
    let jpy = read(&render("jpy.json")).text();
    assert!(jpy.contains("33,333"));
    assert!(jpy.contains("99,999"));
    assert!(jpy.contains("JPY 10,000"));
    assert!(jpy.contains("JPY 109,999"));
    assert!(jpy.contains("Consumption tax (10%)"));
    let eur = read(&render("eur_no_tax.json")).text();
    assert!(eur.contains("EUR 252.38"));
    assert!(eur.contains("102.38"));
    assert!(eur.contains("Müller Übersetzungen"));
    assert!(eur.contains("Café Olé GmbH"));
    assert!(eur.contains("40212 Düsseldorf"));
    assert!(!eur.contains("Tax"));
    assert!(!eur.contains("NOTES"));
}

#[test]
fn different_invoices_give_different_files_and_one_invoice_gives_the_same_bytes() {
    let a = render("basic.json");
    let b = render("jpy.json");
    let c = render("eur_no_tax.json");
    assert_eq!(a, render("basic.json"));
    assert_ne!(a, b);
    assert_ne!(a, c);
    assert_ne!(b, c);
}

#[test]
fn a4_invoices_use_an_a4_media_box() {
    assert!(contains(
        &render("eur_no_tax.json"),
        "/MediaBox [0 0 595.28 841.89]"
    ));
    assert!(contains(&render("basic.json"), "/MediaBox [0 0 612 792]"));
}

#[test]
fn text_outside_winansi_prints_as_a_question_mark() {
    let src = r#"{"invoice_number": "U-1", "issue_date": "2026-01-01", "due_date": "2026-01-02",
        "currency": "EUR", "seller": {"name": "Œuvre “Studio” €"}, "buyer": {"name": "日本 Ltd"},
        "items": [{"description": "Ünïcödé", "quantity": 1, "unit_price": 1}]}"#;
    let data = render_json(src);
    let text = read(&data).text();
    assert!(text.contains("“Studio” €"));
    assert!(text.contains("?? Ltd"));
    assert!(text.contains("Ünïcödé"));
    // The title in the document info is the invoice number.
    assert!(contains(&data, "/Title (Invoice U-1)"));
}

#[test]
fn long_notes_continue_on_a_new_page() {
    let notes = (1..=40)
        .map(|i| format!("Note line {i}"))
        .collect::<Vec<_>>()
        .join("\\n");
    let src = format!(
        r#"{{"invoice_number": "N-1", "issue_date": "2026-01-01", "due_date": "2026-01-02",
        "currency": "USD", "seller": {{"name": "S"}}, "buyer": {{"name": "B"}},
        "items": [{{"description": "x", "quantity": 1, "unit_price": 1}}], "notes": "{notes}"}}"#
    );
    let r = read(&render_json(&src));
    assert_eq!(r.pages.len(), 2);
    assert!(r.pages[0].contains("NOTES"));
    assert!(r.pages[1].contains("Note line 40"));
    assert!(
        !r.pages[1].contains("Description"),
        "notes pages don't repeat the table header"
    );
}

#[test]
fn the_reader_rejects_broken_files() {
    let good = render("basic.json");
    assert!(read_back(&good).is_ok());
    // Shift every object by one byte: the xref offsets no longer match.
    let mut shifted = good.clone();
    shifted.insert(10, b' ');
    assert!(read_back(&shifted).is_err());
    // A content stream with the wrong /Length.
    let at = good.windows(8).position(|w| w == b"/Length ").unwrap() + 8;
    let mut long = good.clone();
    long[at] = if good[at] == b'9' { b'8' } else { b'9' };
    assert!(read_back(&long).is_err());
    assert!(read_back(&good[..good.len() - 1]).is_err());
}
