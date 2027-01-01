//! The songs and demonstrations that come with Studio.
use super::open::{Opener, Source};
use crate::document::Error;
use pert_ui::MenuItem;
use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    authoring::save::LoadedProject,
};

pub(in crate::app) struct Example {
    key: &'static str,
    name: &'static str,
    about: &'static str,
    archive: &'static [u8],
}

macro_rules! examples {
    ($($key:literal, $file:literal, $name:literal, $about:literal;)*) => {
        &[$(Example {
            key: $key,
            name: $name,
            about: $about,
            archive: include_bytes!(concat!(
                "../../../../../assets/examples/native-projects/", $file, ".ptz.zip"
            )),
        }),*]
    };
}

const EXAMPLES: &[Example] = examples! {
    "stockholm", "Escape from Stockholm", "Escape from Stockholm",
        "dark synthwave";
    "oxygene", "Oxygene Dreams (80s Techno)", "Oxygene Dreams",
        "80s techno";
    "neuro", "Neuro F#m 174-extended", "Neuro F#m 174",
        "drum and bass";
    "neon", "Neon Horizon", "Neon Horizon",
        "thirteen synth instruments";
    "tango", "Karu Sydän — Suomalainen Tango", "Karu Sydän",
        "Finnish tango";
    "expression", "Expression & Note-Processor Demo", "Expression and Note FX",
        "accents, glides, vibrato and more, one at a time";
    "ornaments", "Ornament Demo", "Ornaments",
        "flam, drag, ruff, roll and grace notes";
    "sidechain", "Sidechain Demo", "Sidechain",
        "a kick that ducks other sounds";
    "grids", "Chrome & Graph Teaching Demo", "Note Grid and Mod Grid",
        "one graph changes notes, another a track's volume";
};

/// One item for each example. It opens as a copy without a file, so that saving never
/// touches the example.
pub(in crate::app) fn menu(opener: &Opener) -> Vec<MenuItem> {
    let item = |example: &'static Example| {
        let opener = opener.clone();
        let label = format!("{} · {}", example.name, example.about);
        MenuItem::new(example.key, label, move |cx| {
            opener.open(cx, Source::Example(example), Some(opener.revision()))
        })
    };
    EXAMPLES.iter().map(item).collect()
}

impl Example {
    pub(super) fn load(&self) -> Result<LoadedProject, Error> {
        let mut bytes = std::io::Cursor::new(self.archive);
        let DecodedArchive::Native {
            document, assets, ..
        } = archive::decode(&mut bytes, ArchiveLimits::DEFAULT)?
        else {
            return Err("Expected a native example".into());
        };
        Ok(LoadedProject::new(document.into_candidate(), assets)?)
    }
}

#[cfg(test)]
mod tests;
