#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use winosrust_app::ui;

fn main() -> Result<(), slint::PlatformError> {
    ui::run(ui::Options::from_args(std::env::args().skip(1)))
}
