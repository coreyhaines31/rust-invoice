# rust-invoice

`rust-invoice` turns an invoice written as JSON into a clean, printable PDF. It's one small native binary written in Rust. It calculates line totals, subtotal, tax and total in exact decimal arithmetic, and refuses invalid input with a non-zero exit status and a message that names the bad field.

This is the Rust version of [blood-invoice](https://github.com/coreyhaines31/blood-invoice). It reads the same JSON, takes the same arguments, names bad fields with the same messages, uses the same exit codes and lays out the same PDF. There is also a Go version, [`go-invoice`](https://github.com/coreyhaines31/go-invoice).

It doesn't use a browser, a network connection, an account or any hosted service. The PDF uses the standard Helvetica fonts that every PDF reader has, so nothing is embedded or fetched, and the same JSON always gives the same PDF bytes.

![A rendered sample invoice](docs/sample-invoice.png)

## Build

You need Rust 1.85 or newer ([rustup.rs](https://rustup.rs)).

```sh
git clone https://github.com/coreyhaines31/rust-invoice && cd rust-invoice
cargo test                 # unit and integration tests
cargo build --release      # native binary at target/release/rust-invoice
```

To install it on your `PATH` instead, run `cargo install --path .`.

### Dependencies

None. The tool uses only the Rust standard library, including its own small JSON reader and PDF writer, so `Cargo.lock` lists just this crate. The optional end-to-end script, `tests/e2e.sh`, needs `qpdf` and `poppler-utils` (`apt install qpdf poppler-utils` or `brew install qpdf poppler`).

## Run

```sh
target/release/rust-invoice fixtures/basic.json invoice.pdf
# wrote invoice.pdf
# invoice INV-1001: 3 items, subtotal USD 3,864.88, tax USD 318.85, total USD 4,183.73

target/release/rust-invoice --check fixtures/basic.json   # validate and print totals, write nothing
# invoice INV-1001: 3 items, subtotal USD 3,864.88, tax USD 318.85, total USD 4,183.73

target/release/rust-invoice fixtures/invalid/zero_quantity.json out.pdf
# error: fixtures/invalid/zero_quantity.json: items[0].quantity: must be greater than zero
echo $?
# 1

target/release/rust-invoice --help
```

| Exit status | Meaning |
|---|---|
| 0 | Success |
| 1 | Invalid invoice: malformed JSON, a missing or unknown field, a bad value. Nothing is written. |
| 2 | Usage error |
| 3 | The input couldn't be read or the output couldn't be written |

Errors go to stderr, such as `error: in.json: items[1].quantity: must be greater than zero`. The PDF is written to a temporary file next to the output and then renamed into place, so a failed run never leaves a half-written file.

## Input format

```json
{
  "invoice_number": "INV-1001",
  "issue_date": "2026-12-01",
  "due_date": "2026-12-31",
  "currency": "USD",
  "seller": {
    "name": "Northwind Studio LLC",
    "address": ["100 Market Street, Suite 4", "San Francisco, CA 94105"],
    "email": "billing@northwind.example",
    "tax_id": "12-3456789"
  },
  "buyer": { "name": "Contoso Coffee Co.", "address": "22 Bean Avenue\nPortland, OR 97201" },
  "items": [
    { "description": "Website redesign", "quantity": 1, "unit_price": 2500.00 },
    { "description": "Consulting hours", "quantity": 7.5, "unit_price": "150" }
  ],
  "tax": { "label": "Sales tax", "rate": 8.25 },
  "notes": "Payment by bank transfer within 30 days.",
  "page_size": "Letter"
}
```

| Field | Required | Rules |
|---|---|---|
| `invoice_number` | yes | Up to 40 bytes |
| `issue_date`, `due_date` | yes | Real calendar dates as `YYYY-MM-DD`; the due date can't be before the issue date |
| `currency` | yes | Three capital letters (ISO 4217). Sets the decimal places: 2 for most, 0 for JPY, KRW and others, 3 for KWD, BHD and others |
| `seller`, `buyer` | yes | `name` is required. Optional `address` (string with line breaks, or array of lines), `email`, `phone`, `tax_id` |
| `items` | yes | 1 to 1,000 items, each with `description`, `quantity` (above zero, up to 3 decimal places) and `unit_price` (zero or more, no more decimal places than the currency has) |
| `tax` | no | `rate` is a percentage from 0 to 100 with up to 3 decimal places; `label` defaults to `Tax` and is up to 40 bytes |
| `notes` | no | Free text; line breaks are kept |
| `page_size` | no | `Letter` (default) or `A4` |

Numbers can be JSON numbers or strings (`12.5` or `"12.50"`). They're read from their exact digits, never through floating point. Unknown fields and repeated keys are refused, so a typo like `tax_rate` fails loudly instead of being ignored. Text fields are trimmed and can be up to 2,000 bytes.

### How totals are calculated

1. Each line amount is quantity × unit price, rounded half up to the currency's minor unit.
2. The subtotal is the sum of the rounded line amounts.
3. Tax is subtotal × rate, rounded half up.
4. The total is subtotal + tax.

## Tests

- `cargo test` runs the unit tests in `src/` and the integration tests in `tests/`. The unit tests check JSON parsing, decimal parsing and rounding against hand-computed totals, calendar dates, every refusal message, text encoding and wrapping, and the command's output and exit codes. The integration tests read every rendered PDF back with a strict reader in `tests/common/` that checks the header, that each xref offset points at its object, the page tree and each content stream's length, and then confirm the totals appear in the page text. They also check that different invoices give different files, the same invoice gives identical bytes, long invoices and notes continue on new pages, and the built binary refuses every file in `fixtures/invalid/` with exit status 1 and no output file.
- `tests/e2e.sh target/release/rust-invoice` runs the release binary on the fixtures, validates each PDF with `qpdf --check`, reads its text with poppler's `pdftotext`, and checks exit codes.

All tests use the local files in `fixtures/` and temporary directories. None touch the network.

CI (`.github/workflows/ci.yml`) runs `cargo test`, `cargo clippy --all-targets`, `cargo build --release` and the end-to-end script on stable Rust, and `cargo test` on Rust 1.85.1.

## Limits of v1

- **Text is WinAnsi only.** English and most Western European text prints correctly (é, ü, ß, €, curly quotes). Characters outside Windows-1252, such as CJK, Cyrillic, Greek or emoji, print as `?`. Fixing that needs an embedded Unicode font.
- **One tax rate on the whole invoice.** There are no per-line tax rates, compound taxes, discounts, credits, negative lines, shipping lines or partial payments.
- **No branding.** There's no logo, color theme or custom font, and the layout is fixed.
- **No currency symbols.** Amounts show the ISO code, such as `USD 1,234.50`, with comma thousands separators and a period for decimals, whatever the locale.
- **Widths outside ASCII are estimates.** Accented letters use approximate widths when wrapping text, so a line of accented capitals can sit slightly off.
- **The header isn't split across pages.** Items and notes continue on new pages, but a seller or buyer with dozens of address lines runs off the first page.
- **Limits on size:** up to 1,000 items, 2,000 bytes per text field, and amounts that fit in 64-bit integers.
- **Plain output.** The PDF is uncompressed PDF 1.4 with no PDF/A conformance, tagging for screen readers, signatures or e-invoicing formats such as Factur-X or UBL.
- **PDF only.** There is no HTML, PNG or JSON output, and no server mode; it's a command that reads one file and writes one file.

## License

MIT. See [LICENSE](LICENSE).

## Related

If you want a full invoicing app rather than a command-line renderer, [Invoice Command](https://invoicecommand.com/) is a free, open-source invoicing app with PDF export.

## Other Rust primitives

Other small open-source tools in the same set of Rust primitives:

- [rust-analytics](https://github.com/coreyhaines31/rust-analytics): a small self-hosted collector for pageviews and custom events
- [rust-seo-crawler](https://github.com/coreyhaines31/rust-seo-crawler): crawls a site and reports SEO problems
- [rust-forms](https://github.com/coreyhaines31/rust-forms): a single-binary endpoint that stores HTML form submissions
- [rust-links](https://github.com/coreyhaines31/rust-links): a short-link and UTM redirector with click reports
- [rust-email-verifier](https://github.com/coreyhaines31/rust-email-verifier): checks whether an email address can receive mail
- [rust-sitemap](https://github.com/coreyhaines31/rust-sitemap): checks sitemaps and robots.txt, and generates sitemaps
- [rust-structured-data](https://github.com/coreyhaines31/rust-structured-data): checks a page's JSON-LD structured data
- [rust-og-image](https://github.com/coreyhaines31/rust-og-image): writes 1200x630 Open Graph PNG images
- [rust-link-preview](https://github.com/coreyhaines31/rust-link-preview): reads a page's title, description, and Open Graph and Twitter tags
- [rust-uptime](https://github.com/coreyhaines31/rust-uptime): checks a site's status, response time, and TLS certificate expiry
- [rust-webhooks](https://github.com/coreyhaines31/rust-webhooks): stores incoming webhooks and forwards them with retries
- [rust-email-auth](https://github.com/coreyhaines31/rust-email-auth): checks a domain's SPF, DMARC, and DKIM records
- [rust-llms-txt](https://github.com/coreyhaines31/rust-llms-txt): checks that a site's llms.txt exists and has the usual shape
