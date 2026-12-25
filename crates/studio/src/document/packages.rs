//! Export a selected instrument or module group with the portable provenance policy.
use super::*;
use perty_files::native_project::PackageSelection;
use perty_project::{
    format::FormatReadLimits,
    identity::{EditorLayoutId, GroupId, InstrumentId},
    sampling::SourceProvenancePolicy,
    standalone::{
        PackageExportOptions, PresetExportSelection, ProvenanceRedactionCount,
        SelectionReportCount, TemplateGroupSelection, TemplateMetadata,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Selection {
    Instrument(InstrumentId),
    Group(EditorLayoutId, GroupId),
}

impl Document {
    pub fn export_package(
        &self,
        expected: ExpectedRevision,
        selected: Selection,
        destination: &Path,
    ) -> Result<String, Error> {
        crate::isolation::files()?;
        let selection = match selected {
            Selection::Instrument(id) => {
                PackageSelection::Preset(PresetExportSelection::Instrument(id))
            }
            Selection::Group(layout, group) => {
                let snapshot = self.snapshot();
                let item = snapshot
                    .document()
                    .data()
                    .editor
                    .layouts
                    .iter()
                    .find(|row| row.id == layout)
                    .and_then(|row| row.groups.iter().find(|row| row.id == group))
                    .ok_or("Selected module group no longer exists")?;
                PackageSelection::Template(
                    TemplateGroupSelection {
                        layout,
                        group,
                        graph: None,
                    },
                    TemplateMetadata {
                        name: item.name.clone(),
                        color: item.color,
                        author_text: None,
                        description: None,
                        category: None,
                        tags: Vec::new(),
                    },
                )
            }
        };
        let destination = SavePath::try_from(std::path::absolute(destination)?)?;
        let exported = self.workspace.files.borrow_mut().export_package(
            &self.id,
            expected,
            selection,
            PackageExportOptions {
                provenance: SourceProvenancePolicy::Redact,
                members: FormatReadLimits::DEFAULT,
                redactions: ProvenanceRedactionCount::new(65536),
                selection_report: SelectionReportCount::new(65536),
            },
            &destination,
        )?;
        Ok(format!(
            "Exported {} · selection report {:?} · {} provenance entries removed",
            destination.as_path().display(),
            exported.report().changes(),
            exported.image().redactions().len()
        ))
    }
}
