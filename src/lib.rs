//! Turns an invoice written as JSON into a printable PDF.
//!
//! [`parse_invoice`] reads and validates the JSON and calculates the totals in
//! exact decimal arithmetic; [`render_pdf`] lays the invoice out and returns
//! the bytes of a PDF that uses only the standard Helvetica fonts.

pub mod cli;
pub mod json;
pub mod model;
pub mod money;
pub mod pdf_file;
pub mod pdf_text;
pub mod render;

pub use model::{parse_invoice, Invoice};
pub use money::InvalidInput;
pub use render::render_pdf;
