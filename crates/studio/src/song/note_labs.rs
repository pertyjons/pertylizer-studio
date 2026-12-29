//! Detached playback exercises derived from the bundled native examples.
use super::{ArchiveLimits, DecodedArchive, Error, ProjectCandidate, Song, archive};
use perty_project::{assets::CanonicalAssets, values::ProjectSeed};

const GRAPH_DEMO: &[u8] = include_bytes!(
    "../../../../assets/examples/native-projects/Chrome & Graph Teaching Demo.ptz.zip"
);
const NOTE_DEMO: &[u8] = include_bytes!(
    "../../../../assets/examples/native-projects/Expression & Note-Processor Demo.ptz.zip"
);

impl Song {
    /// The graph demo without its Mod Grids.
    pub(crate) fn note_grid_lab() -> Result<Self, Error> {
        let (mut project, assets) = example(GRAPH_DEMO, "Note Grid Lab")?;
        project.editor.layouts.retain(|layout| {
            !project
                .mod_grids
                .iter()
                .any(|grid| layout.scope.graph() == Some(grid.data().id))
        });
        project.mod_grids.clear();
        project.metadata.description = "Note Grid edition of Chrome & Graph Teaching Demo. Mod Grids omitted. Project seed 73.".into();
        Self::from_document(crate::document::open_core(project, assets)?)
    }

    /// The graph demo, whose Mod Grids move single tracks that share one instrument.
    pub(crate) fn mod_grid_lab() -> Result<Self, Error> {
        let (mut project, assets) = example(GRAPH_DEMO, "Mod Grid Lab")?;
        project.metadata.description =
            "Mod Grid edition of Chrome & Graph Teaching Demo. Project seed 73.".into();
        Self::from_document(crate::document::open_core(project, assets)?)
    }

    pub(crate) fn note_fx_lab() -> Result<Self, Error> {
        let (project, assets) = example(NOTE_DEMO, "Note FX Lab")?;
        Self::from_document(crate::document::open_core(project, assets)?)
    }
}

fn example(bytes: &[u8], name: &str) -> Result<(ProjectCandidate, CanonicalAssets), Error> {
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut std::io::Cursor::new(bytes), ArchiveLimits::DEFAULT)?
    else {
        return Err("Expected a native example".into());
    };
    let mut project = document.into_candidate();
    project.metadata.name = name.to_owned();
    project.seed = Some(ProjectSeed::new(73));
    Ok((project, assets))
}
