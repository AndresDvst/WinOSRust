#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::process::ExitCode;

use winosrust_app::ui;
use winosrust_core::cli::{Command, parse};

fn main() -> ExitCode {
    #[cfg(windows)]
    winosrust_worker::restrict_dll_search();
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Ok(Command::Worker(task)) = parse(args.clone()) {
        return winosrust_worker::run_cli(task);
    }
    let options = match ui::Options::from_args(args) {
        Ok(options) => options,
        Err(err) => {
            eprintln!("winosrust: {err}");
            return ExitCode::from(2);
        }
    };
    match ui::run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("winosrust: {err}");
            ExitCode::FAILURE
        }
    }
}
