//! Prepared note transforms and their parts.
use super::*;

/// Unfiltered transform material plus its original source intent. Probability,
/// expression execution and placement/pass window/cut laws still need lowering.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PreparedNoteTransforms {
    pub(super) stream_rejections: Vec<NoteStreamRejection>,
    pub(super) sources: PreparedNoteSources,
    pub(super) notes: Vec<NoteSourceRecord>,
    pub(super) work: NoteTransformWork,
}
impl PreparedNoteTransforms {
    pub const fn sources(&self) -> &PreparedNoteSources {
        &self.sources
    }
    pub fn notes(&self) -> &[NoteSourceRecord] {
        &self.notes
    }
    pub const fn work(&self) -> NoteTransformWork {
        self.work
    }
}

#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PreparedScriptedNoteTransforms {
    pub(super) material: PreparedSeededNoteTransforms,
    pub(super) script_rejections: NoteMaterialCount,
    pub(super) diagnostics: Vec<NoteScriptDiagnostic>,
}
#[must_use]
pub(crate) struct ScriptedPreparationParts {
    pub sources: PreparedNoteSources,
    pub notes: Vec<NoteSourceRecord>,
    pub work: NoteTransformWork,
    pub probability_rejections: NoteMaterialCount,
    pub script_rejections: NoteMaterialCount,
    pub diagnostics: Vec<NoteScriptDiagnostic>,
    pub stream_rejections: Vec<NoteStreamRejection>,
}
impl PreparedScriptedNoteTransforms {
    pub(crate) fn into_preparation_parts(self) -> ScriptedPreparationParts {
        let PreparedSeededNoteTransforms {
            material,
            probability_rejections,
        } = self.material;
        ScriptedPreparationParts {
            stream_rejections: material.stream_rejections,
            sources: material.sources,
            notes: material.notes,
            work: material.work,
            probability_rejections,
            script_rejections: self.script_rejections,
            diagnostics: self.diagnostics,
        }
    }

    pub fn notes(&self) -> &[NoteSourceRecord] {
        self.material.notes()
    }
    pub const fn sources(&self) -> &PreparedNoteSources {
        self.material.sources()
    }
    pub const fn work(&self) -> NoteTransformWork {
        self.material.work()
    }
    pub const fn probability_rejections(&self) -> NoteMaterialCount {
        self.material.probability_rejections()
    }
    pub const fn script_rejections(&self) -> NoteMaterialCount {
        self.script_rejections
    }
    pub fn diagnostics(&self) -> &[NoteScriptDiagnostic] {
        &self.diagnostics
    }
}

/// Seeded material is separate from the legacy unfiltered four-stage family.
/// Scalar controls and generation are selected by the preparing entry point.
/// Other expressions, Script and playback/admission qualification remain pending.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct PreparedSeededNoteTransforms {
    pub(super) material: PreparedNoteTransforms,
    pub(super) probability_rejections: NoteMaterialCount,
}
impl PreparedSeededNoteTransforms {
    pub const fn sources(&self) -> &PreparedNoteSources {
        self.material.sources()
    }
    pub fn notes(&self) -> &[NoteSourceRecord] {
        self.material.notes()
    }
    pub const fn work(&self) -> NoteTransformWork {
        self.material.work()
    }
    pub const fn probability_rejections(&self) -> NoteMaterialCount {
        self.probability_rejections
    }
}
