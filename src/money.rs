//! Exact decimal arithmetic for invoice amounts. Every amount is an integer
//! count of a currency's minor unit (cents for USD), so no value goes through
//! floating point.

use std::fmt;

/// Why a piece of invoice data was refused. `path` names the field, such as
/// `items[2].quantity`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidInput {
    pub path: String,
    pub msg: String,
}

impl InvalidInput {
    pub fn new(path: &str, msg: impl Into<String>) -> Self {
        InvalidInput {
            path: path.to_string(),
            msg: msg.into(),
        }
    }
}

impl fmt::Display for InvalidInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() {
            f.write_str(&self.msg)
        } else {
            write!(f, "{}: {}", self.path, self.msg)
        }
    }
}

impl std::error::Error for InvalidInput {}

/// Quantities keep three decimal places: 1.5 hours is 1500.
pub const QTY_DIGITS: u32 = 3;
/// Tax rates are percentages with three decimal places: 8.25% is 8250.
pub const RATE_DIGITS: u32 = 3;

/// ISO 4217 currencies whose minor unit is not 1/100.
const ZERO_DECIMAL: [&str; 16] = [
    "BIF", "CLP", "DJF", "GNF", "ISK", "JPY", "KMF", "KRW", "PYG", "RWF", "UGX", "UYI", "VND",
    "VUV", "XAF", "XOF",
];
const THREE_DECIMAL: [&str; 7] = ["BHD", "IQD", "JOD", "KWD", "LYD", "OMR", "TND"];

/// How many decimal places a currency's minor unit has.
pub fn currency_digits(code: &str) -> u32 {
    if ZERO_DECIMAL.contains(&code) {
        0
    } else if THREE_DECIMAL.contains(&code) {
        3
    } else {
        2
    }
}

/// `10^n` for the small exponents used here.
pub fn pow10(n: u32) -> u64 {
    10u64.pow(n)
}

/// Parses a plain non-negative decimal such as `12`, `12.5` or `0.125` into an
/// integer scaled by `10^digits`. Signs, exponents and more than `digits`
/// fractional digits are refused, so a price never silently loses a fraction
/// of a cent.
pub fn parse_decimal(text: &str, digits: u32, path: &str) -> Result<u64, InvalidInput> {
    if text.is_empty() {
        return Err(InvalidInput::new(path, "must be a number"));
    }
    let not_plain = || InvalidInput::new(path, format!("\"{text}\" is not a plain decimal number"));
    let too_large = || InvalidInput::new(path, format!("\"{text}\" is too large"));
    let mut whole: u64 = 0;
    let mut frac: u64 = 0;
    let mut frac_len: u32 = 0;
    let mut int_len: u32 = 0;
    let mut seen_dot = false;
    for b in text.bytes() {
        match b {
            b'.' => {
                if seen_dot || int_len == 0 {
                    return Err(not_plain());
                }
                seen_dot = true;
            }
            b'0'..=b'9' => {
                let d = u64::from(b - b'0');
                if seen_dot {
                    frac_len += 1;
                    if frac_len > digits {
                        let what = if digits == 0 {
                            "no decimal places".to_string()
                        } else {
                            format!("at most {digits} decimal places")
                        };
                        return Err(InvalidInput::new(
                            path,
                            format!("\"{text}\" has too many decimal places (allowed: {what})"),
                        ));
                    }
                    frac = frac * 10 + d;
                } else {
                    int_len += 1;
                    if int_len > 15 {
                        return Err(too_large());
                    }
                    whole = whole * 10 + d;
                }
            }
            _ => return Err(not_plain()),
        }
    }
    if seen_dot && frac_len == 0 {
        return Err(not_plain());
    }
    let scaled = whole.checked_mul(pow10(digits)).ok_or_else(too_large)?;
    Ok(scaled + frac * pow10(digits - frac_len))
}

/// `a * b / div`, rounded half up, failing instead of overflowing.
pub fn mul_div_round(a: u64, b: u64, div: u64, path: &str) -> Result<u64, InvalidInput> {
    let product = a
        .checked_mul(b)
        .ok_or_else(|| InvalidInput::new(path, "amount is too large"))?;
    let round_up = product % div >= div - product % div;
    Ok(product / div + u64::from(round_up))
}

pub fn checked_sum(a: u64, b: u64, path: &str) -> Result<u64, InvalidInput> {
    a.checked_add(b)
        .ok_or_else(|| InvalidInput::new(path, "amount is too large"))
}

/// Formats a scaled integer with thousands separators and exactly `digits`
/// decimals: `format_fixed(123456, 2)` is `1,234.56`.
pub fn format_fixed(value: u64, digits: u32) -> String {
    let scale = pow10(digits);
    let w = (value / scale).to_string();
    let mut out = String::with_capacity(w.len() + w.len() / 3 + digits as usize + 1);
    for (i, c) in w.chars().enumerate() {
        if i > 0 && (w.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if digits > 0 {
        out.push('.');
        out.push_str(&format!(
            "{:0width$}",
            value % scale,
            width = digits as usize
        ));
    }
    out
}

/// Formats a scaled integer with only the decimals it needs: a quantity of
/// 1500 milli-units is `1.5`, 2000 is `2`.
pub fn format_trimmed(value: u64, digits: u32) -> String {
    let s = format_fixed(value, digits);
    if digits == 0 {
        return s;
    }
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// An amount with its currency code, such as `USD 1,234.50`.
pub fn format_money(minor: u64, currency: &str) -> String {
    format!(
        "{currency} {}",
        format_fixed(minor, currency_digits(currency))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_parse_exactly_into_minor_units() {
        assert_eq!(parse_decimal("12", 2, "p"), Ok(1200));
        assert_eq!(parse_decimal("12.5", 2, "p"), Ok(1250));
        assert_eq!(parse_decimal("0.07", 2, "p"), Ok(7));
        assert_eq!(parse_decimal("1.125", 3, "p"), Ok(1125));
        assert_eq!(parse_decimal("1000", 0, "p"), Ok(1000));
        assert_eq!(parse_decimal("007.10", 2, "p"), Ok(710));
        assert_eq!(
            parse_decimal("999999999999999", 3, "p"),
            Ok(999_999_999_999_999_000)
        );
    }

    #[test]
    fn decimals_with_extra_places_or_odd_syntax_are_refused() {
        for (text, digits) in [
            ("0.125", 2),
            ("5.5", 0),
            ("-1", 2),
            ("+1", 2),
            ("1e3", 2),
            (".5", 2),
            ("5.", 2),
            ("1.2.3", 2),
            ("", 2),
            ("1 000", 2),
            ("1,000", 2),
            ("9999999999999999", 2),
        ] {
            assert!(
                parse_decimal(text, digits, "p").is_err(),
                "accepted {text:?}"
            );
        }
        // 15 integer digits scaled by 10^5 no longer fits in 64 bits.
        assert!(parse_decimal("999999999999999", 5, "p").is_err());
    }

    #[test]
    fn refusals_name_the_field() {
        let e = parse_decimal("abc", 2, "items[0].unit_price").unwrap_err();
        assert_eq!(
            e.to_string(),
            "items[0].unit_price: \"abc\" is not a plain decimal number"
        );
        let e = parse_decimal("0.125", 2, "p").unwrap_err();
        assert_eq!(
            e.to_string(),
            "p: \"0.125\" has too many decimal places (allowed: at most 2 decimal places)"
        );
        let e = parse_decimal("5.5", 0, "p").unwrap_err();
        assert_eq!(
            e.to_string(),
            "p: \"5.5\" has too many decimal places (allowed: no decimal places)"
        );
        assert_eq!(InvalidInput::new("", "bare").to_string(), "bare");
    }

    #[test]
    fn rounding_is_half_up_on_the_exact_product() {
        // 1.5 x 0.33 = 0.495 -> 0.50
        assert_eq!(mul_div_round(1500, 33, 1000, "p"), Ok(50));
        // 1.4 x 0.33 = 0.462 -> 0.46
        assert_eq!(mul_div_round(1400, 33, 1000, "p"), Ok(46));
        // Exactly half rounds up; just under half rounds down.
        assert_eq!(mul_div_round(4950, 1, 100, "p"), Ok(50));
        assert_eq!(mul_div_round(4949, 1, 100, "p"), Ok(49));
        // With an odd divisor there is no exact half.
        assert_eq!(mul_div_round(1, 1, 3, "p"), Ok(0));
        assert_eq!(mul_div_round(2, 1, 3, "p"), Ok(1));
        assert!(mul_div_round(u64::MAX, 2, 1, "p").is_err());
        assert!(checked_sum(u64::MAX, 1, "p").is_err());
        assert_eq!(checked_sum(2, 3, "p"), Ok(5));
    }

    #[test]
    fn amounts_format_with_separators_and_currency_digits() {
        assert_eq!(format_fixed(0, 2), "0.00");
        assert_eq!(format_fixed(5, 2), "0.05");
        assert_eq!(format_fixed(123456789, 2), "1,234,567.89");
        assert_eq!(format_fixed(100000, 0), "100,000");
        assert_eq!(format_fixed(1500, 3), "1.500");
        assert_eq!(format_trimmed(1500, 3), "1.5");
        assert_eq!(format_trimmed(2000, 3), "2");
        assert_eq!(format_trimmed(125, 3), "0.125");
        assert_eq!(format_trimmed(10_000_000, 3), "10,000");
        assert_eq!(format_trimmed(100, 0), "100");
        assert_eq!(format_money(1234550, "USD"), "USD 12,345.50");
        assert_eq!(format_money(1200, "JPY"), "JPY 1,200");
        assert_eq!(format_money(1500, "KWD"), "KWD 1.500");
    }

    #[test]
    fn currencies_know_their_minor_units() {
        assert_eq!(currency_digits("USD"), 2);
        assert_eq!(currency_digits("EUR"), 2);
        assert_eq!(currency_digits("JPY"), 0);
        assert_eq!(currency_digits("KRW"), 0);
        assert_eq!(currency_digits("KWD"), 3);
        assert_eq!(currency_digits("BHD"), 3);
    }
}
