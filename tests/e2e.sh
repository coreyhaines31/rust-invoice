#!/bin/sh
# End-to-end checks for the built binary, using only the local fixtures.
# Validates each PDF with qpdf, reads its text with poppler's pdftotext, and
# checks exit codes for invalid input.
#
# usage: tests/e2e.sh [path/to/rust-invoice]
set -eu

cd "$(dirname "$0")/.."
bin=${1:-target/release/rust-invoice}
for tool in qpdf pdftotext pdfinfo; do
  command -v "$tool" >/dev/null || { echo "e2e: needs $tool (apt install qpdf poppler-utils)" >&2; exit 2; }
done
[ -x "$bin" ] || { echo "e2e: no binary at $bin; run: cargo build --release" >&2; exit 2; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
failures=0
pass() { printf 'ok   %s\n' "$1"; }
fail() { printf 'FAIL %s\n' "$1"; failures=$((failures + 1)); }

# fixture, expected page count, then strings the PDF text must contain.
check_valid() {
  name=$1 pages=$2
  shift 2
  out="$tmp/$name.pdf"
  if ! "$bin" "fixtures/$name.json" "$out" >/dev/null; then
    fail "$name: exited non-zero"
    return
  fi
  if qpdf --check "$out" >/dev/null 2>&1; then pass "$name: qpdf --check"; else fail "$name: qpdf --check"; fi
  got=$(pdfinfo "$out" | awk '/^Pages:/ { print $2 }')
  if [ "$got" = "$pages" ]; then pass "$name: $pages page(s)"; else fail "$name: expected $pages pages, got $got"; fi
  pdftotext -layout "$out" "$tmp/$name.txt"
  for want in "$@"; do
    if grep -qF -- "$want" "$tmp/$name.txt"; then pass "$name: shows \"$want\""; else fail "$name: missing \"$want\""; fi
  done
}

# Totals below were worked out by hand, not taken from the program.
check_valid basic 1 "INV-1001" "USD 3,864.88" "Sales tax (8.25%)" "USD 318.85" "USD 4,183.73" "239.88"
check_valid eur_no_tax 1 "Müller Übersetzungen" "Café Olé GmbH" "102.38" "EUR 252.38"
check_valid jpy 1 "33,333" "JPY 10,000" "JPY 109,999"
check_valid many_items 4 "Line item 60" "USD 600.00" "USD 30.00" "USD 630.00" "Page 4 of 4"

"$bin" fixtures/basic.json "$tmp/basic2.pdf" >/dev/null
if cmp -s "$tmp/basic.pdf" "$tmp/basic2.pdf"; then pass "same input gives identical bytes"; else fail "same input gave different bytes"; fi
for other in eur_no_tax jpy many_items; do
  if cmp -s "$tmp/basic.pdf" "$tmp/$other.pdf"; then fail "basic and $other are identical"; else pass "basic and $other differ"; fi
done

for f in fixtures/invalid/*.json; do
  name=$(basename "$f" .json)
  set +e
  "$bin" "$f" "$tmp/invalid.pdf" >/dev/null 2>"$tmp/err"
  code=$?
  set -e
  if [ "$code" = 1 ] && [ ! -e "$tmp/invalid.pdf" ] && grep -q '^error: ' "$tmp/err"; then
    pass "invalid/$name: exit 1, no file"
  else
    fail "invalid/$name: exit $code"
  fi
done

set +e
"$bin" >/dev/null 2>&1; usage=$?
"$bin" fixtures/does-not-exist.json "$tmp/x.pdf" >/dev/null 2>&1; missing=$?
set -e
if [ "$usage" = 2 ]; then pass "no arguments: exit 2"; else fail "no arguments: exit $usage"; fi
if [ "$missing" = 3 ]; then pass "missing input: exit 3"; else fail "missing input: exit $missing"; fi

if [ "$failures" -ne 0 ]; then
  echo "e2e: $failures check(s) failed" >&2
  exit 1
fi
echo "e2e: all checks passed"
