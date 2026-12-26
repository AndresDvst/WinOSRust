#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

use winosrust_app::ui;

fn main() -> ExitCode {
    let options = match ui::Options::from_args(std::env::args_os().skip(1)) {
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
