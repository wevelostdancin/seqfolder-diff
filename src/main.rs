#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cpui::{App, Options, Ui};

#[derive(Default)]
struct SeqFolderDiff;

impl App for SeqFolderDiff {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.column().p(24).gap(12).children(|ui| {
            ui.heading("SeqFolder Diff");
            ui.text(
                "Bootstrap skeleton — manifest creation and verification are not implemented yet.",
            )
            .muted();
            ui.text("See docs/product-brief.md for the planned MVP.");
        });
    }
}

fn main() -> Result<(), cpui::Error> {
    cpui::run(Options::new("SeqFolder Diff").size(720, 480), SeqFolderDiff)
}
