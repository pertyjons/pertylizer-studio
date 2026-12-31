//! Settings of a playing plan that change without a new plan (prototype).
mod cost;
mod driven;
mod exchange;
mod fields;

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

fn open(path: &PathBuf) -> Result<ProjectSnapshot, Box<dyn std::error::Error>> {
    let bytes = fs::read(path)?;
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(bytes), ArchiveLimits::DEFAULT)?
    else {
        return Err("not a native project".into());
    };
    let mut registry = OpenInstanceRegistry::new(OpenInstanceCount::new(1));
    Ok(registry.open(document.into_candidate(), assets)?.snapshot())
}
