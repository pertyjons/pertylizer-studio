//! Edits of a playing plan: settings that need no new plan, and what goes on into one.
mod cables;
mod cost;
mod driven;
mod exchange;
mod fields;
mod rows;
mod scripts;
mod tails;

use perty_project::{
    archive::{self, ArchiveLimits, DecodedArchive},
    authoring::revision::{OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot},
};
use perty_render::owned_patch::jobs::JobError;
use std::{fs, io::Cursor, path::PathBuf};

type Test = Result<(), Box<dyn std::error::Error>>;

fn bundled(folder: &str) -> Result<Vec<PathBuf>, Box<dyn std::error::Error>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = Vec::new();
    for entry in fs::read_dir(root.join(folder))? {
        let path = entry?.path();
        if path.to_string_lossy().ends_with(".ptz.zip") {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}
