#![forbid(unsafe_code)]

mod app;
#[cfg(test)]
mod audition_tests;
mod cli;
mod components;
mod console;
mod document;
mod icons;
#[cfg(target_os = "linux")]
mod isolation;
mod mcp;
mod new_file;
mod scripting;
mod song;
#[cfg(test)]
mod test_files;
mod views;

#[cfg(test)]
use pert_ui::prelude::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    cli::run()
}

#[cfg(test)]
const TEST_MONO: &[u8] = include_bytes!("../tests/fonts/NotoSansMono.ttf");

#[cfg(test)]
fn test_runtime() -> Runtime {
    let fonts = pert_ui::FontSource::fixed(
        pert_ui::FontData::from_static(pert_ui_noto::SANS),
        pert_ui::FontData::from_static(TEST_MONO),
    )
    .expect("valid bundled test fonts");
    Runtime::with_fonts(fonts)
}
