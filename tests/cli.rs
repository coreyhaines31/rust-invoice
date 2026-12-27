//! End-to-end checks of the built `rust-invoice` binary, using only the local
//! fixtures. Each PDF is read back with the strict reader in `common`.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::{fixture, read_back};

const BIN: &str = env!("CARGO_BIN_EXE_rust-invoice");

/// A fresh directory under the system temp dir, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let p =
            std::env::temp_dir().join(format!("rust-invoice-e2e-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> Output {
    Command::new(BIN)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn code(o: &Output) -> i32 {
    o.status.code().expect("exited normally")
}

fn stdout(o: &Output) -> String {
    String::from_utf8(o.stdout.clone()).unwrap()
}

fn stderr(o: &Output) -> String {
    String::from_utf8(o.stderr.clone()).unwrap()
}

/// Renders a fixture, checks the page count and that the text shows every
/// wanted string, and returns the PDF bytes. Totals were worked out by hand,
/// not taken from the program.
fn check_valid(dir: &TempDir, name: &str, pages: usize, want: &[&str]) -> Vec<u8> {
    let out = dir.join(&format!("{name}.pdf"));
    let o = run(&[fixture(&format!("{name}.json")), out.clone()]);
    assert_eq!(code(&o), 0, "{name}: {}", stderr(&o));
    assert_eq!(stderr(&o), "");
    let data = fs::read(&out).unwrap();
    let r = read_back(&data).unwrap_or_else(|e| panic!("{name}: bad PDF: {e}"));
    assert_eq!(r.pages.len(), pages, "{name}: page count");
    let text = r.text();
    for w in want {
        assert!(text.contains(w), "{name}: missing {w:?}");
    }
    data
}

#[test]
fn fixtures_render_with_hand_checked_totals() {
    let dir = TempDir::new("valid");
    let basic = check_valid(
        &dir,
        "basic",
        1,
        &[
            "INV-1001",
            "USD 3,864.88",
            "Sales tax (8.25%)",
            "USD 318.85",
            "USD 4,183.73",
            "239.88",
        ],
    );
    let eur = check_valid(
        &dir,
        "eur_no_tax",
        1,
        &[
            "Müller Übersetzungen",
            "Café Olé GmbH",
            "102.38",
            "EUR 252.38",
        ],
    );
    let jpy = check_valid(&dir, "jpy", 1, &["33,333", "JPY 10,000", "JPY 109,999"]);
    let many = check_valid(
        &dir,
        "many_items",
        4,
        &[
            "Line item 60",
            "USD 600.00",
            "USD 30.00",
            "USD 630.00",
            "Page 4 of 4",
        ],
    );

    let again = dir.join("basic2.pdf");
    assert_eq!(code(&run(&[fixture("basic.json"), again.clone()])), 0);
    assert_eq!(
        fs::read(again).unwrap(),
        basic,
        "same input gives identical bytes"
    );
    for other in [&eur, &jpy, &many] {
        assert_ne!(&basic, other);
    }
}

#[test]
fn the_summary_is_printed_after_writing() {
    let dir = TempDir::new("summary");
    let out = dir.join("invoice.pdf");
    let o = run(&[fixture("basic.json"), out.clone()]);
    assert_eq!(
        stdout(&o),
        format!(
            "wrote {}\ninvoice INV-1001: 3 items, subtotal USD 3,864.88, tax USD 318.85, total USD 4,183.73\n",
            out.display()
        )
    );
    let o = run(&[fixture("eur_no_tax.json"), dir.join("eur.pdf")]);
    assert!(
        stdout(&o).ends_with("invoice 2026-0042: 2 items, subtotal EUR 252.38, total EUR 252.38\n")
    );
}

#[test]
fn check_validates_and_writes_nothing() {
    let dir = TempDir::new("check");
    let o = Command::new(BIN)
        .arg("--check")
        .arg(fixture("jpy.json"))
        .current_dir(&dir.0)
        .output()
        .unwrap();
    assert_eq!(code(&o), 0);
    assert_eq!(
        stdout(&o),
        "invoice JP-7: 1 item, subtotal JPY 99,999, tax JPY 10,000, total JPY 109,999\n"
    );
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
    let o = run(&[Path::new("--check"), &fixture("invalid/zero_quantity.json")]);
    assert_eq!(code(&o), 1);
    assert!(
        stderr(&o).ends_with("zero_quantity.json: items[0].quantity: must be greater than zero\n")
    );
}

#[test]
fn every_invalid_fixture_exits_1_and_writes_no_file() {
    let dir = TempDir::new("invalid");
    let out = dir.join("invalid.pdf");
    let mut n = 0;
    for entry in fs::read_dir(fixture("invalid")).unwrap() {
        let path = entry.unwrap().path();
        let o = run(&[path.clone(), out.clone()]);
        assert_eq!(code(&o), 1, "{}", path.display());
        assert!(!out.exists(), "{}: wrote a file", path.display());
        let err = stderr(&o);
        assert!(
            err.starts_with(&format!("error: {}: ", path.display())),
            "{err}"
        );
        assert_eq!(err.lines().count(), 1);
        assert_eq!(stdout(&o), "");
        n += 1;
    }
    assert_eq!(n, 12);
    assert_eq!(
        fs::read_dir(&dir.0).unwrap().count(),
        0,
        "no temporary files left behind"
    );
}

#[test]
fn usage_and_file_errors_have_their_own_exit_codes() {
    let dir = TempDir::new("codes");
    let none: [&str; 0] = [];
    let o = run(&none);
    assert_eq!(code(&o), 2);
    assert!(stderr(&o).starts_with("usage: rust-invoice INPUT.json OUTPUT.pdf"));
    assert_eq!(code(&run(&["only.json"])), 2);
    assert_eq!(code(&run(&["--bogus", "x"])), 2);
    assert_eq!(code(&run(&["a", "b", "c"])), 2);
    assert_eq!(code(&run(&["same.json", "same.json"])), 2);

    let help = run(&["--help"]);
    assert_eq!(code(&help), 0);
    assert!(stdout(&help)
        .contains("Exit status: 0 success, 1 invalid invoice, 2 usage error, 3 file error."));

    let missing = fixture("does-not-exist.json");
    let o = run(&[missing.clone(), dir.join("x.pdf")]);
    assert_eq!(code(&o), 3);
    assert_eq!(
        stderr(&o),
        format!("error: cannot read {}: no such file\n", missing.display())
    );
    assert!(!dir.join("x.pdf").exists());

    let unwritable = dir.join("missing-dir/out.pdf");
    let o = run(&[fixture("basic.json"), unwritable.clone()]);
    assert_eq!(code(&o), 3);
    assert_eq!(
        stderr(&o),
        format!(
            "error: cannot write {}: no such file\n",
            unwritable.display()
        )
    );
}

#[cfg(unix)]
#[test]
fn non_utf8_arguments_are_a_usage_error() {
    use std::os::unix::ffi::OsStrExt;
    let o = run(&[
        std::ffi::OsStr::from_bytes(b"\xff.json"),
        std::ffi::OsStr::new("out.pdf"),
    ]);
    assert_eq!(code(&o), 2);
}
