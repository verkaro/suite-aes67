//! `a67-return`: the proof of concept's program (`POC.md`).

mod args;

use std::process::ExitCode;

fn main() -> ExitCode {
    match args::command(std::env::args().skip(1)).and_then(args::Command::run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("a67-return: {e}");
            ExitCode::FAILURE
        }
    }
}
