#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod theme;

fn main() -> Result<(), cpui::Error> {
    app::run()
}
