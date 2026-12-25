//! Detached playback exercises derived from the bundled native examples.
use super::{ArchiveLimits, DecodedArchive, Error, Song, archive};
use perty_project::values::ProjectSeed;

impl Song {
    pub(crate) fn note_grid_lab() -> Result<Self, Error> {
        Self::note_lab(
            include_bytes!(
                "../../../../assets/examples/native-projects/Chrome & Graph Teaching Demo.ptz.zip"
            ),
            "Note Grid Lab",
        )
    }

    pub(crate) fn note_fx_lab() -> Result<Self, Error> {
        Self::note_lab(
            include_bytes!(
                "../../../../assets/examples/native-projects/Expression & Note-Processor Demo.ptz.zip"
            ),
            "Note FX Lab",
        )
    }

    fn note_lab(bytes: &[u8], name: &str) -> Result<Self, Error> {
        let DecodedArchive::Native {
            document, assets, ..
        } = archive::decode(&mut std::io::Cursor::new(bytes), ArchiveLimits::DEFAULT)?
        else {
            return Err("Expected a native Note Grid example".into());
        };
        let mut project = document.into_candidate();
        project.metadata.name = name.to_owned();
        project.seed = Some(ProjectSeed::new(73));
        // The demo's Mod Grids move single tracks that share one instrument, which cannot play.
        if !project.mod_grids.is_empty() {
            project.editor.layouts.retain(|layout| {
                !project
                    .mod_grids
                    .iter()
                    .any(|grid| layout.scope.graph() == Some(grid.data().id))
            });
            project.mod_grids.clear();
            project.metadata.description = "Note Grid edition of Chrome & Graph Teaching Demo. Mod Grids omitted for playback. Project seed 73.".into();
        }
        Self::from_document(crate::document::open_core(project, assets)?)
    }
}
