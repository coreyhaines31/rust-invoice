//! The `rust-invoice` command: read invoice JSON, write a PDF.

use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::Path;

use crate::model::{parse_invoice, Invoice};
use crate::money::format_money;
use crate::render::render_pdf;

pub const EXIT_OK: u8 = 0;
pub const EXIT_INVALID: u8 = 1;
pub const EXIT_USAGE: u8 = 2;
pub const EXIT_IO: u8 = 3;

const USAGE: &str = "\
usage: rust-invoice INPUT.json OUTPUT.pdf
       rust-invoice --check INPUT.json

Reads an invoice from INPUT.json and writes it as a PDF to OUTPUT.pdf.
--check validates the invoice and prints its totals without writing a file.

Exit status: 0 success, 1 invalid invoice, 2 usage error, 3 file error.
";

fn io_message(e: &io::Error, doing: &str, path: &str) -> String {
    let why = match e.kind() {
        ErrorKind::NotFound => "no such file",
        ErrorKind::PermissionDenied => "permission denied",
        ErrorKind::IsADirectory => "is a directory",
        ErrorKind::NotADirectory => "a parent is not a directory",
        _ => "I/O error",
    };
    format!("error: cannot {doing} {path}: {why}")
}

/// One line with the invoice's item count and totals.
pub fn summary(inv: &Invoice) -> String {
    let items = match inv.lines.len() {
        1 => "1 item".to_string(),
        n => format!("{n} items"),
    };
    let money = |v| format_money(v, &inv.currency);
    let mut s = format!(
        "invoice {}: {items}, subtotal {}",
        inv.number,
        money(inv.subtotal)
    );
    if inv.tax.is_some() {
        s.push_str(&format!(", tax {}", money(inv.tax_amount)));
    }
    s.push_str(&format!(", total {}", money(inv.total)));
    s
}

/// Writes `data` to `path` through a temporary file in the same directory and
/// a rename, so a failed run never leaves a half-written file behind.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from(ErrorKind::IsADirectory))?;
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(format!(".{}.tmp", std::process::id()));
    let tmp = dir.join(tmp_name);
    let result = (|| {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Prints `text` to `out`, returning the exit status: `EXIT_IO` when it can't
/// be written, such as a closed pipe.
fn say(out: &mut dyn Write, text: &str) -> u8 {
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => EXIT_OK,
        Err(_) => EXIT_IO,
    }
}

fn complain(err: &mut dyn Write, text: &str) {
    // Nothing more can be done when stderr itself is gone.
    let _ = writeln!(err, "{text}");
}

/// Runs the command with `args` (not including the program name) and returns
/// its exit status.
pub fn run(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    if args.len() == 1 && (args[0] == "-h" || args[0] == "--help") {
        return say(out, USAGE);
    }
    let check_only = args.len() == 2 && args[0] == "--check";
    if args.len() != 2 || (!check_only && args[0].starts_with('-')) {
        complain(err, USAGE.trim());
        return EXIT_USAGE;
    }
    let input = if check_only { &args[1] } else { &args[0] };
    if !check_only && args[0] == args[1] {
        complain(err, "error: the output file must not be the input file");
        return EXIT_USAGE;
    }
    let src = match fs::read(input) {
        Ok(s) => s,
        Err(e) => {
            complain(err, &io_message(&e, "read", input));
            return EXIT_IO;
        }
    };
    let inv = match parse_invoice(&src) {
        Ok(inv) => inv,
        Err(e) => {
            complain(err, &format!("error: {input}: {e}"));
            return EXIT_INVALID;
        }
    };
    if check_only {
        return say(out, &format!("{}\n", summary(&inv)));
    }
    let output = &args[1];
    if let Err(e) = write_atomic(Path::new(output), &render_pdf(&inv)) {
        complain(err, &io_message(&e, "write", output));
        return EXIT_IO;
    }
    say(out, &format!("wrote {output}\n{}\n", summary(&inv)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const SMALL_INVOICE: &str = r#"{
      "invoice_number": "T-1",
      "issue_date": "2026-01-01",
      "due_date": "2026-01-31",
      "currency": "USD",
      "seller": { "name": "Seller" },
      "buyer": { "name": "Buyer" },
      "items": [{ "description": "Widget", "quantity": 3, "unit_price": "0.99" }],
      "tax": { "rate": 10 }
    }"#;

    /// A fresh directory under the system temp dir, removed when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let n = N.fetch_add(1, Ordering::SeqCst);
            let p =
                std::env::temp_dir().join(format!("rust-invoice-unit-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }

        fn path(&self, name: &str) -> String {
            self.0.join(name).to_string_lossy().into_owned()
        }

        fn entries(&self) -> usize {
            fs::read_dir(&self.0).unwrap().count()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct Ran {
        code: u8,
        out: String,
        err: String,
    }

    fn run_with(args: &[&str]) -> Ran {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&args, &mut out, &mut err);
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    #[test]
    fn a_valid_invoice_is_written_as_a_pdf_and_its_totals_printed() {
        let dir = TempDir::new();
        let (input, output) = (dir.path("in.json"), dir.path("out.pdf"));
        fs::write(&input, SMALL_INVOICE).unwrap();
        let r = run_with(&[&input, &output]);
        assert_eq!(r.code, EXIT_OK, "{}", r.err);
        assert!(fs::read(&output).unwrap().starts_with(b"%PDF-"));
        // 3 x 0.99 = 2.97; 10% tax = 0.297 -> 0.30; total 3.27
        assert_eq!(
            r.out,
            format!("wrote {output}\ninvoice T-1: 1 item, subtotal USD 2.97, tax USD 0.30, total USD 3.27\n")
        );
        assert_eq!(r.err, "");
        // Only the input and the PDF: no temporary file is left behind.
        assert_eq!(dir.entries(), 2);
    }

    #[test]
    fn check_prints_totals_without_writing_a_file() {
        let dir = TempDir::new();
        let input = dir.path("in.json");
        fs::write(&input, SMALL_INVOICE).unwrap();
        let r = run_with(&["--check", &input]);
        assert_eq!(r.code, EXIT_OK);
        assert!(r.out.contains("total USD 3.27"));
        assert!(!r.out.contains("wrote"));
        assert_eq!(dir.entries(), 1);
    }

    #[test]
    fn an_invoice_without_tax_leaves_tax_out_of_the_summary() {
        let dir = TempDir::new();
        let input = dir.path("in.json");
        let untaxed = SMALL_INVOICE.replace(",\n      \"tax\": { \"rate\": 10 }", "");
        assert_ne!(untaxed, SMALL_INVOICE);
        fs::write(&input, untaxed).unwrap();
        let r = run_with(&["--check", &input]);
        assert_eq!(
            r.out,
            "invoice T-1: 1 item, subtotal USD 2.97, total USD 2.97\n"
        );
    }

    #[test]
    fn invalid_input_exits_1_and_writes_nothing() {
        let dir = TempDir::new();
        let (input, output) = (dir.path("bad.json"), dir.path("out.pdf"));
        fs::write(
            &input,
            SMALL_INVOICE.replace("\"quantity\": 3", "\"quantity\": -3"),
        )
        .unwrap();
        let r = run_with(&[&input, &output]);
        assert_eq!(r.code, EXIT_INVALID);
        assert!(!Path::new(&output).exists());
        assert!(
            r.err
                .starts_with(&format!("error: {input}: items[0].quantity: ")),
            "{}",
            r.err
        );
        assert_eq!(r.out, "");
    }

    #[test]
    fn usage_errors_exit_2() {
        let dir = TempDir::new();
        let same = dir.path("same.json");
        fs::write(&same, SMALL_INVOICE).unwrap();
        assert_eq!(run_with(&[]).code, EXIT_USAGE);
        assert_eq!(run_with(&["only.json"]).code, EXIT_USAGE);
        assert_eq!(run_with(&["a.json", "b.pdf", "c"]).code, EXIT_USAGE);
        assert_eq!(run_with(&["--bogus", "x"]).code, EXIT_USAGE);
        assert_eq!(run_with(&["--check"]).code, EXIT_USAGE);
        let r = run_with(&[&same, &same]);
        assert_eq!(r.code, EXIT_USAGE);
        assert_eq!(r.err, "error: the output file must not be the input file\n");
        assert_eq!(fs::read_to_string(&same).unwrap(), SMALL_INVOICE);
        let r = run_with(&[]);
        assert!(r
            .err
            .starts_with("usage: rust-invoice INPUT.json OUTPUT.pdf\n"));
        assert_eq!(r.out, "");
        let help = run_with(&["--help"]);
        assert_eq!(help.code, EXIT_OK);
        assert_eq!(help.out, USAGE);
        assert_eq!(run_with(&["-h"]).code, EXIT_OK);
    }

    #[test]
    fn a_missing_input_file_exits_3() {
        let dir = TempDir::new();
        let missing = dir.path("missing.json");
        let r = run_with(&[&missing, &dir.path("out.pdf")]);
        assert_eq!(r.code, EXIT_IO);
        assert_eq!(
            r.err,
            format!("error: cannot read {missing}: no such file\n")
        );
        let r = run_with(&[&dir.path(""), &dir.path("out.pdf")]);
        assert_eq!(r.code, EXIT_IO);
        assert!(r.err.ends_with(": is a directory\n"), "{}", r.err);
    }

    #[test]
    fn an_unwritable_output_exits_3_and_leaves_nothing() {
        let dir = TempDir::new();
        let input = dir.path("in.json");
        fs::write(&input, SMALL_INVOICE).unwrap();
        let output = dir.path("no-such-dir/out.pdf");
        let r = run_with(&[&input, &output]);
        assert_eq!(r.code, EXIT_IO);
        assert_eq!(
            r.err,
            format!("error: cannot write {output}: no such file\n")
        );
        // Writing over a directory fails without touching it.
        fs::create_dir(dir.path("taken")).unwrap();
        let r = run_with(&[&input, &dir.path("taken")]);
        assert_eq!(r.code, EXIT_IO);
        assert!(Path::new(&dir.path("taken")).is_dir());
        assert_eq!(dir.entries(), 2);
    }

    #[test]
    fn an_existing_output_is_replaced() {
        let dir = TempDir::new();
        let (input, output) = (dir.path("in.json"), dir.path("out.pdf"));
        fs::write(&input, SMALL_INVOICE).unwrap();
        fs::write(&output, "old").unwrap();
        assert_eq!(run_with(&[&input, &output]).code, EXIT_OK);
        assert!(fs::read(&output).unwrap().starts_with(b"%PDF-1.4"));
    }

    /// A writer that always fails, like a closed pipe.
    struct Broken;

    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(ErrorKind::BrokenPipe))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_failed_stdout_write_exits_3() {
        let dir = TempDir::new();
        let input = dir.path("in.json");
        fs::write(&input, SMALL_INVOICE).unwrap();
        let args = vec!["--check".to_string(), input];
        assert_eq!(run(&args, &mut Broken, &mut Vec::new()), EXIT_IO);
        assert_eq!(
            run(&["--help".to_string()], &mut Broken, &mut Vec::new()),
            EXIT_IO
        );
    }
}
