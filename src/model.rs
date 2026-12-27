//! The invoice document: reading it from JSON, refusing anything that would
//! print a wrong or ambiguous invoice, and calculating its totals.

use std::collections::HashSet;

use crate::json::{self, Value};
use crate::money::{
    checked_sum, currency_digits, mul_div_round, parse_decimal, pow10, InvalidInput, QTY_DIGITS,
    RATE_DIGITS,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Party {
    pub name: String,
    /// Address lines, then email, phone and tax ID when given.
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub description: String,
    /// Thousandths of a unit (`QTY_DIGITS`).
    pub quantity: u64,
    /// Minor currency units.
    pub unit_price: u64,
    /// `quantity * unit_price`, rounded half up to a minor unit.
    pub amount: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tax {
    pub label: String,
    /// Thousandths of a percent (`RATE_DIGITS`): 8.25% is 8250.
    pub rate: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageSize {
    #[default]
    Letter,
    A4,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invoice {
    pub number: String,
    pub issue_date: String,
    pub due_date: String,
    pub currency: String,
    pub seller: Party,
    pub buyer: Party,
    pub lines: Vec<Line>,
    pub tax: Option<Tax>,
    pub notes: String,
    pub page_size: PageSize,
    pub subtotal: u64,
    pub tax_amount: u64,
    pub total: u64,
}

pub const MAX_ITEMS: usize = 1000;
pub const MAX_TEXT: usize = 2000;
const MAX_QUANTITY: u64 = 1_000_000_000_000;
/// Short fields sit in fixed spots on the page.
pub const MAX_SHORT: usize = 40;

type Result<T> = std::result::Result<T, InvalidInput>;

/// Reads, validates and totals an invoice from JSON bytes.
pub fn parse_invoice(src: &[u8]) -> Result<Invoice> {
    let root = json::parse(src).map_err(|e| InvalidInput::new("", format!("invalid JSON: {e}")))?;
    read_invoice(&root)
}

fn join_path(base: &str, key: &str) -> String {
    if base.is_empty() {
        key.to_string()
    } else {
        format!("{base}.{key}")
    }
}

fn wrong_kind(v: &Value, want: &str, path: &str) -> InvalidInput {
    InvalidInput::new(path, format!("must be {want}, found {}", v.kind_name()))
}

/// The fields of an object, in file order.
fn fields<'a>(v: &'a Value, path: &str) -> Result<&'a [(String, Value)]> {
    match v {
        Value::Object(f) => Ok(f),
        _ => Err(wrong_kind(v, "an object", path)),
    }
}

/// Refuses repeated keys, so `{"total": 1, "total": 2}` can't pick one silently.
fn note_key(seen: &mut HashSet<String>, key: &str, path: &str) -> Result<()> {
    if seen.insert(key.to_string()) {
        Ok(())
    } else {
        Err(InvalidInput::new(path, "appears more than once"))
    }
}

fn unknown_key(path: &str) -> InvalidInput {
    InvalidInput::new(path, "is not a known field")
}

fn required(path: &str) -> InvalidInput {
    InvalidInput::new(path, "is required")
}

/// A string field: trimmed, at most `MAX_TEXT` bytes, and non-empty when `required`.
fn read_text(v: &Value, path: &str, required: bool) -> Result<String> {
    let Value::Str(s) = v else {
        return Err(wrong_kind(v, "a string", path));
    };
    let s = s.trim();
    if required && s.is_empty() {
        return Err(InvalidInput::new(path, "must not be empty"));
    }
    if s.len() > MAX_TEXT {
        return Err(InvalidInput::new(
            path,
            format!("is longer than {MAX_TEXT} bytes"),
        ));
    }
    Ok(s.to_string())
}

/// A required string field of at most `MAX_SHORT` bytes.
fn read_short(v: &Value, path: &str) -> Result<String> {
    let s = read_text(v, path, true)?;
    if s.len() > MAX_SHORT {
        return Err(InvalidInput::new(
            path,
            format!("is longer than {MAX_SHORT} bytes"),
        ));
    }
    Ok(s)
}

/// A number written as a JSON number (`12.5`) or a string (`"12.50"`), kept as
/// its exact digits.
fn read_number_text<'a>(v: &'a Value, path: &str) -> Result<&'a str> {
    match v {
        Value::Number(n) => Ok(n),
        Value::Str(s) => Ok(s.trim()),
        _ => Err(wrong_kind(v, "a number", path)),
    }
}

fn is_leap(y: u32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

/// Checks a calendar date written `YYYY-MM-DD`.
pub fn check_date(s: &str, path: &str) -> Result<()> {
    let bad = || InvalidInput::new(path, format!("\"{s}\" is not a date in YYYY-MM-DD form"));
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return Err(bad());
    }
    let mut n = [0u32; 8];
    for (slot, i) in n.iter_mut().zip([0, 1, 2, 3, 5, 6, 8, 9]) {
        if !b[i].is_ascii_digit() {
            return Err(bad());
        }
        *slot = u32::from(b[i] - b'0');
    }
    let year = n[0] * 1000 + n[1] * 100 + n[2] * 10 + n[3];
    let month = n[4] * 10 + n[5];
    let day = n[6] * 10 + n[7];
    if year < 1 || !(1..=12).contains(&month) || day < 1 {
        return Err(bad());
    }
    let days = match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if day > days {
        return Err(InvalidInput::new(
            path,
            format!("\"{s}\" is not a real date"),
        ));
    }
    Ok(())
}

/// `address` may be one string with line breaks or an array of strings.
fn read_address(v: &Value, path: &str, lines: &mut Vec<String>) -> Result<()> {
    match v {
        Value::Str(_) => {
            let text = read_text(v, path, false)?;
            lines.extend(
                text.split('\n')
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(String::from),
            );
            Ok(())
        }
        Value::Array(items) => {
            for (i, e) in items.iter().enumerate() {
                let t = read_text(e, &format!("{path}[{i}]"), false)?;
                if !t.is_empty() {
                    lines.push(t);
                }
            }
            Ok(())
        }
        _ => Err(InvalidInput::new(
            path,
            "must be a string or an array of strings",
        )),
    }
}

fn read_party(v: &Value, path: &str) -> Result<Party> {
    let mut seen = HashSet::new();
    let mut name = None;
    let mut lines = Vec::new();
    let (mut email, mut phone, mut tax_id) = (String::new(), String::new(), String::new());
    for (key, value) in fields(v, path)? {
        let p = join_path(path, key);
        note_key(&mut seen, key, &p)?;
        match key.as_str() {
            "name" => name = Some(read_text(value, &p, true)?),
            "address" => read_address(value, &p, &mut lines)?,
            "email" => email = read_text(value, &p, false)?,
            "phone" => phone = read_text(value, &p, false)?,
            "tax_id" => tax_id = read_text(value, &p, false)?,
            _ => return Err(unknown_key(&p)),
        }
    }
    let name = name.ok_or_else(|| required(&join_path(path, "name")))?;
    if !email.is_empty() {
        lines.push(email);
    }
    if !phone.is_empty() {
        lines.push(phone);
    }
    if !tax_id.is_empty() {
        lines.push(format!("Tax ID: {tax_id}"));
    }
    Ok(Party { name, lines })
}

/// Reads an item's description and quantity. Its `unit_price` needs the
/// currency's digits, and the currency may come later in the file, so the
/// price is returned unread for `finish_line`.
fn read_line<'a>(v: &'a Value, path: &str) -> Result<(Line, &'a Value)> {
    let mut seen = HashSet::new();
    let mut description = None;
    let mut quantity = None;
    let mut unit_price = None;
    for (key, value) in fields(v, path)? {
        let p = join_path(path, key);
        note_key(&mut seen, key, &p)?;
        match key.as_str() {
            "description" => description = Some(read_text(value, &p, true)?),
            "quantity" => {
                let q = parse_decimal(read_number_text(value, &p)?, QTY_DIGITS, &p)?;
                if q == 0 {
                    return Err(InvalidInput::new(&p, "must be greater than zero"));
                }
                if q > MAX_QUANTITY {
                    return Err(InvalidInput::new(&p, "is too large"));
                }
                quantity = Some(q);
            }
            "unit_price" => unit_price = Some(value),
            _ => return Err(unknown_key(&p)),
        }
    }
    let description = description.ok_or_else(|| required(&join_path(path, "description")))?;
    let quantity = quantity.ok_or_else(|| required(&join_path(path, "quantity")))?;
    let unit_price = unit_price.ok_or_else(|| required(&join_path(path, "unit_price")))?;
    Ok((
        Line {
            description,
            quantity,
            unit_price: 0,
            amount: 0,
        },
        unit_price,
    ))
}

/// Parses an item's `unit_price` in the invoice currency and fills in its amount.
fn finish_line(price: &Value, path: &str, digits: u32, line: &mut Line) -> Result<()> {
    let p = join_path(path, "unit_price");
    line.unit_price = parse_decimal(read_number_text(price, &p)?, digits, &p)?;
    line.amount = mul_div_round(line.quantity, line.unit_price, pow10(QTY_DIGITS), path)?;
    Ok(())
}

fn read_tax(v: &Value, path: &str) -> Result<Tax> {
    let mut seen = HashSet::new();
    let mut label = "Tax".to_string();
    let mut rate = None;
    for (key, value) in fields(v, path)? {
        let p = join_path(path, key);
        note_key(&mut seen, key, &p)?;
        match key.as_str() {
            "label" => label = read_short(value, &p)?,
            "rate" => {
                let r = parse_decimal(read_number_text(value, &p)?, RATE_DIGITS, &p)?;
                if r > 100 * pow10(RATE_DIGITS) {
                    return Err(InvalidInput::new(&p, "must be a percentage from 0 to 100"));
                }
                rate = Some(r);
            }
            _ => return Err(unknown_key(&p)),
        }
    }
    let rate = rate.ok_or_else(|| required(&join_path(path, "rate")))?;
    Ok(Tax { label, rate })
}

fn read_currency(v: &Value, path: &str) -> Result<String> {
    let code = read_text(v, path, true)?;
    if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(InvalidInput::new(
            path,
            format!("\"{code}\" is not a three-letter ISO 4217 code such as USD"),
        ));
    }
    Ok(code)
}

fn read_date(v: &Value, path: &str) -> Result<String> {
    let d = read_text(v, path, true)?;
    check_date(&d, path)?;
    Ok(d)
}

fn read_invoice(root: &Value) -> Result<Invoice> {
    let mut seen = HashSet::new();
    let mut number = None;
    let mut issue_date = None;
    let mut due_date = None;
    let mut currency = None;
    let mut seller = None;
    let mut buyer = None;
    let mut items: Option<Vec<(Line, &Value)>> = None;
    let mut tax = None;
    let mut notes = String::new();
    let mut page_size = PageSize::Letter;
    for (key, value) in fields(root, "the invoice")? {
        let p = key.as_str();
        note_key(&mut seen, key, p)?;
        match p {
            "invoice_number" => number = Some(read_short(value, p)?),
            "issue_date" => issue_date = Some(read_date(value, p)?),
            "due_date" => due_date = Some(read_date(value, p)?),
            "currency" => currency = Some(read_currency(value, p)?),
            "seller" => seller = Some(read_party(value, p)?),
            "buyer" => buyer = Some(read_party(value, p)?),
            "items" => {
                let Value::Array(list) = value else {
                    return Err(wrong_kind(value, "an array", p));
                };
                if list.len() > MAX_ITEMS {
                    return Err(InvalidInput::new(
                        p,
                        format!("has more than {MAX_ITEMS} items"),
                    ));
                }
                if list.is_empty() {
                    return Err(InvalidInput::new(p, "must list at least one item"));
                }
                let read: Result<Vec<_>> = list
                    .iter()
                    .enumerate()
                    .map(|(i, e)| read_line(e, &format!("items[{i}]")))
                    .collect();
                items = Some(read?);
            }
            "tax" => {
                tax = match value {
                    Value::Null => None,
                    _ => Some(read_tax(value, p)?),
                }
            }
            "notes" => {
                notes = match value {
                    Value::Null => String::new(),
                    _ => read_text(value, p, false)?,
                }
            }
            "page_size" => {
                page_size = match read_text(value, p, true)?.as_str() {
                    "Letter" | "letter" => PageSize::Letter,
                    "A4" | "a4" => PageSize::A4,
                    _ => return Err(InvalidInput::new(p, "must be \"Letter\" or \"A4\"")),
                }
            }
            _ => return Err(unknown_key(p)),
        }
    }
    let number = number.ok_or_else(|| required("invoice_number"))?;
    let issue_date = issue_date.ok_or_else(|| required("issue_date"))?;
    let due_date = due_date.ok_or_else(|| required("due_date"))?;
    let currency = currency.ok_or_else(|| required("currency"))?;
    let seller = seller.ok_or_else(|| required("seller"))?;
    let buyer = buyer.ok_or_else(|| required("buyer"))?;
    let items = items.ok_or_else(|| required("items"))?;
    // Both are checked YYYY-MM-DD dates, so text order is date order.
    if due_date < issue_date {
        return Err(InvalidInput::new("due_date", "is before issue_date"));
    }

    let digits = currency_digits(&currency);
    let mut subtotal = 0u64;
    let mut lines = Vec::with_capacity(items.len());
    for (i, (mut line, price)) in items.into_iter().enumerate() {
        finish_line(price, &format!("items[{i}]"), digits, &mut line)?;
        subtotal = checked_sum(subtotal, line.amount, "items")?;
        lines.push(line);
    }
    let tax_amount = match &tax {
        Some(t) => mul_div_round(subtotal, t.rate, 100 * pow10(RATE_DIGITS), "tax")?,
        None => 0,
    };
    let total = checked_sum(subtotal, tax_amount, "total")?;
    Ok(Invoice {
        number,
        issue_date,
        due_date,
        currency,
        seller,
        buyer,
        lines,
        tax,
        notes,
        page_size,
        subtotal,
        tax_amount,
        total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn fixture(name: &str) -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join(name);
        std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    fn load(name: &str) -> Invoice {
        parse_invoice(&fixture(name)).unwrap()
    }

    /// The refusal message for some JSON, or "" when it parsed.
    fn refusal(src: &str) -> String {
        parse_invoice(src.as_bytes())
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default()
    }

    fn fixture_refusal(name: &str) -> String {
        refusal(std::str::from_utf8(&fixture(name)).unwrap())
    }

    const SMALL: &str = r#"{
      "invoice_number": "T-1", "issue_date": "2026-01-01", "due_date": "2026-01-31",
      "currency": "USD", "seller": { "name": "Seller" }, "buyer": { "name": "Buyer" },
      "items": [{ "description": "Widget", "quantity": 3, "unit_price": "0.99" }],
      "tax": { "rate": 10 }
    }"#;

    #[test]
    fn basic_invoice_totals_match_a_hand_calculation() {
        let inv = load("basic.json");
        assert_eq!(inv.number, "INV-1001");
        assert_eq!(inv.lines.len(), 3);
        // 1 x 2,500.00 / 12 x 19.99 / 7.5 x 150.00
        assert_eq!(inv.lines[0].amount, 250000);
        assert_eq!(inv.lines[1].amount, 23988);
        assert_eq!(inv.lines[2].amount, 112500);
        assert_eq!(inv.lines[2].quantity, 7500);
        assert_eq!(inv.subtotal, 386488);
        // 8.25% of 3,864.88 is 318.8526
        assert_eq!(inv.tax_amount, 31885);
        assert_eq!(inv.total, 418373);
        assert_eq!(
            inv.buyer.lines,
            ["22 Bean Avenue", "Portland, OR 97201", "ap@contoso.example"]
        );
        assert_eq!(inv.seller.lines[3], "Tax ID: 12-3456789");
        assert_eq!(inv.tax.as_ref().unwrap().label, "Sales tax");
        assert_eq!(inv.page_size, PageSize::Letter);
        assert!(inv.notes.contains('\n'));
    }

    #[test]
    fn line_amounts_round_half_up_and_tax_is_optional() {
        let inv = load("eur_no_tax.json");
        assert_eq!(inv.lines[0].amount, 15000);
        // 2.25 x 45.50 is 102.375
        assert_eq!(inv.lines[1].amount, 10238);
        assert!(inv.tax.is_none());
        assert_eq!(inv.tax_amount, 0);
        assert_eq!(inv.total, 25238);
        assert_eq!(inv.page_size, PageSize::A4);
    }

    #[test]
    fn zero_decimal_currencies_total_in_whole_units() {
        let inv = load("jpy.json");
        assert_eq!(inv.subtotal, 99999);
        // 10% of 99,999 is 9,999.9
        assert_eq!(inv.tax_amount, 10000);
        assert_eq!(inv.total, 109999);
    }

    #[test]
    fn sixty_items_total_correctly() {
        let inv = load("many_items.json");
        assert_eq!(inv.lines.len(), 60);
        assert_eq!(inv.subtotal, 60000);
        assert_eq!(inv.tax_amount, 3000);
        assert_eq!(inv.total, 63000);
    }

    #[test]
    fn invalid_fixtures_are_refused_with_the_field_named() {
        let r = |n: &str| fixture_refusal(&format!("invalid/{n}.json"));
        assert!(r("malformed_json").starts_with("invalid JSON"));
        assert_eq!(r("missing_buyer"), "buyer: is required");
        assert!(r("bad_date").starts_with("due_date: "));
        assert_eq!(r("due_before_issue"), "due_date: is before issue_date");
        assert!(r("bad_currency").starts_with("currency: "));
        assert_eq!(r("empty_items"), "items: must list at least one item");
        assert!(r("negative_quantity").starts_with("items[0].quantity: "));
        assert_eq!(
            r("zero_quantity"),
            "items[0].quantity: must be greater than zero"
        );
        assert!(r("fractional_yen").starts_with("items[0].unit_price: "));
        assert_eq!(r("unknown_field"), "tax_rate: is not a known field");
        assert!(r("price_as_text").starts_with("items[0].unit_price: "));
        assert!(r("tax_over_100").starts_with("tax.rate: "));
    }

    #[test]
    fn every_invalid_fixture_is_refused() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/invalid");
        let mut n = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            assert!(
                parse_invoice(&std::fs::read(&path).unwrap()).is_err(),
                "{}",
                path.display()
            );
            n += 1;
        }
        assert!(n >= 12);
    }

    #[test]
    fn duplicate_keys_and_wrong_types_are_refused() {
        assert_eq!(
            refusal(r#"{"invoice_number": "A", "invoice_number": "B"}"#),
            "invoice_number: appears more than once"
        );
        assert_eq!(
            refusal(r#"{"invoice_number": 7}"#),
            "invoice_number: must be a string, found a number"
        );
        assert_eq!(
            refusal("[1, 2]"),
            "the invoice: must be an object, found an array"
        );
        assert_eq!(
            refusal(r#"{"seller": {"name": "A", "name": "B"}}"#),
            "seller.name: appears more than once"
        );
        assert_eq!(
            refusal(r#"{"items": {}}"#),
            "items: must be an array, found an object"
        );
        assert_eq!(
            refusal(r#"{"seller": "Me"}"#),
            "seller: must be an object, found a string"
        );
        assert_eq!(
            refusal(r#"{"seller": {"name": "A", "fax": "1"}}"#),
            "seller.fax: is not a known field"
        );
        assert_eq!(
            refusal(r#"{"seller": {"address": 5}}"#),
            "seller.address: must be a string or an array of strings"
        );
        assert_eq!(
            refusal(r#"{"seller": {"address": ["a", 5]}}"#),
            "seller.address[1]: must be a string, found a number"
        );
        assert_eq!(
            refusal(r#"{"seller": {"email": "x"}}"#),
            "seller.name: is required"
        );
        assert_eq!(
            refusal(r#"{"seller": {"name": "  "}}"#),
            "seller.name: must not be empty"
        );
    }

    #[test]
    fn required_fields_are_named_in_order() {
        assert_eq!(refusal("{}"), "invoice_number: is required");
        let without = |key: &str| {
            let mut v = json::parse(SMALL.as_bytes()).unwrap();
            if let Value::Object(f) = &mut v {
                f.retain(|(k, _)| k != key);
            }
            read_invoice(&v).unwrap_err().to_string()
        };
        for key in [
            "issue_date",
            "due_date",
            "currency",
            "seller",
            "buyer",
            "items",
        ] {
            assert_eq!(without(key), format!("{key}: is required"));
        }
    }

    #[test]
    fn item_and_tax_fields_are_checked() {
        let with_items = |items: &str| {
            refusal(&SMALL.replace(
                r#"[{ "description": "Widget", "quantity": 3, "unit_price": "0.99" }]"#,
                items,
            ))
        };
        assert_eq!(
            with_items(r#"[{ "quantity": 1, "unit_price": 1 }]"#),
            "items[0].description: is required"
        );
        assert_eq!(
            with_items(r#"[{ "description": "a", "unit_price": 1 }]"#),
            "items[0].quantity: is required"
        );
        assert_eq!(
            with_items(r#"[{ "description": "a", "quantity": 1 }]"#),
            "items[0].unit_price: is required"
        );
        assert_eq!(
            with_items(r#"[{ "description": "a", "quantity": 1, "unit_price": null }]"#),
            "items[0].unit_price: must be a number, found null"
        );
        assert_eq!(with_items(r#"[{ "description": "a", "quantity": 1.0005, "unit_price": 1 }]"#), "items[0].quantity: \"1.0005\" has too many decimal places (allowed: at most 3 decimal places)");
        assert_eq!(
            with_items(r#"[{ "description": "a", "quantity": 1000000000.001, "unit_price": 1 }]"#),
            "items[0].quantity: is too large"
        );
        assert_eq!(
            with_items(r#"[{ "description": "a", "quantity": 1, "unit_price": 1, "sku": "x" }]"#),
            "items[0].sku: is not a known field"
        );
        assert_eq!(
            with_items(r#"[1]"#),
            "items[0]: must be an object, found a number"
        );
        // The line amount itself can overflow even when each part fits.
        assert_eq!(
            with_items(
                r#"[{ "description": "a", "quantity": 999999999, "unit_price": 999999999999999 }]"#
            ),
            "items[0]: amount is too large"
        );
        let many = vec![r#"{"description": "a", "quantity": 1, "unit_price": 1}"#; MAX_ITEMS + 1]
            .join(",");
        assert_eq!(
            with_items(&format!("[{many}]")),
            "items: has more than 1000 items"
        );
        let max =
            vec![r#"{"description": "a", "quantity": 1, "unit_price": 1}"#; MAX_ITEMS].join(",");
        assert_eq!(with_items(&format!("[{max}]")), "");

        let with_tax = |tax: &str| refusal(&SMALL.replace(r#"{ "rate": 10 }"#, tax));
        assert_eq!(with_tax(r#"{ "label": "VAT" }"#), "tax.rate: is required");
        assert_eq!(
            with_tax(r#"{ "rate": 100.001 }"#),
            "tax.rate: must be a percentage from 0 to 100"
        );
        assert_eq!(with_tax(r#"{ "rate": 100 }"#), "");
        assert_eq!(with_tax(r#"{ "rate": 0 }"#), "");
        assert_eq!(with_tax("null"), "");
        assert_eq!(
            with_tax(
                r#"{ "rate": 5, "label": "A label that is far too long to fit in its spot" }"#
            ),
            "tax.label: is longer than 40 bytes"
        );
    }

    #[test]
    fn text_fields_are_trimmed_and_limited() {
        let inv = parse_invoice(SMALL.replace("\"T-1\"", "\"  T-1  \"").as_bytes()).unwrap();
        assert_eq!(inv.number, "T-1");
        assert_eq!(inv.tax.unwrap().label, "Tax");
        let long = "x".repeat(41);
        assert_eq!(
            refusal(&SMALL.replace("T-1", &long)),
            "invoice_number: is longer than 40 bytes"
        );
        let notes = format!(r#""notes": "{}", "currency""#, "n".repeat(MAX_TEXT + 1));
        assert_eq!(
            refusal(&SMALL.replace(r#""currency""#, &notes)),
            "notes: is longer than 2000 bytes"
        );
        assert_eq!(
            refusal(&SMALL.replace(r#""currency": "USD""#, r#""currency": "USDX""#)),
            "currency: \"USDX\" is not a three-letter ISO 4217 code such as USD"
        );
        assert_eq!(
            refusal(&SMALL.replace(r#""currency""#, r#""page_size": "Legal", "currency""#)),
            "page_size: must be \"Letter\" or \"A4\""
        );
        let a4 = parse_invoice(
            SMALL
                .replace(
                    r#""currency""#,
                    r#""page_size": "a4", "notes": null, "currency""#,
                )
                .as_bytes(),
        )
        .unwrap();
        assert_eq!(a4.page_size, PageSize::A4);
        assert_eq!(a4.notes, "");
    }

    #[test]
    fn prices_use_the_currency_even_when_it_comes_last() {
        let src = r#"{"items": [{"description": "a", "quantity": 1, "unit_price": "1.234"}],
            "invoice_number": "K", "issue_date": "2026-01-01", "due_date": "2026-01-01",
            "seller": {"name": "S"}, "buyer": {"name": "B"}, "currency": "KWD"}"#;
        let inv = parse_invoice(src.as_bytes()).unwrap();
        assert_eq!(inv.lines[0].unit_price, 1234);
        assert_eq!(inv.total, 1234);
        assert_eq!(
            refusal(&src.replace("KWD", "USD")),
            "items[0].unit_price: \"1.234\" has too many decimal places (allowed: at most 2 decimal places)"
        );
    }

    #[test]
    fn dates_are_checked_against_the_calendar() {
        assert!(check_date("2024-02-29", "d").is_ok());
        assert!(check_date("2023-02-29", "d").is_err());
        assert!(check_date("1900-02-29", "d").is_err());
        assert!(check_date("2000-02-29", "d").is_ok());
        assert!(check_date("2026-04-31", "d").is_err());
        assert!(check_date("2026-12-31", "d").is_ok());
        assert!(check_date("2026-13-01", "d").is_err());
        assert!(check_date("2026-00-10", "d").is_err());
        assert!(check_date("2026-01-00", "d").is_err());
        assert!(check_date("0000-01-01", "d").is_err());
        assert!(check_date("2026-1-01", "d").is_err());
        assert!(check_date("26-01-2026", "d").is_err());
        assert!(check_date("2026-01-0a", "d").is_err());
        assert!(check_date("2026-01-1é", "d").is_err());
        assert_eq!(
            check_date("2026-02-30", "d").unwrap_err().to_string(),
            "d: \"2026-02-30\" is not a real date"
        );
        assert_eq!(
            check_date("2026/02/03", "d").unwrap_err().to_string(),
            "d: \"2026/02/03\" is not a date in YYYY-MM-DD form"
        );
    }
}
