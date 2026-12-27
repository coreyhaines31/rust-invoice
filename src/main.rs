use std::io;
use std::process::ExitCode;

use invoice::cli::{run, EXIT_USAGE};

fn main() -> ExitCode {
    let Ok(args) = std::env::args_os()
        .skip(1)
        .map(|a| a.into_string())
        .collect::<Result<Vec<_>, _>>()
    else {
        eprintln!("error: arguments must be valid UTF-8");
        return ExitCode::from(EXIT_USAGE);
    };
    ExitCode::from(run(
        &args,
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    ))
}
