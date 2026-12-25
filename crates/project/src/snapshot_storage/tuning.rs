//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
crate::snapshot_storage::scalar!(
    ScaleCents,
    ReferenceFrequency,
    ScaleInterval,
    ScaleDegree,
    TuningSelection
);
crate::snapshot_storage::fields!(ScaleDefinition { period, degrees });
crate::snapshot_storage::fields!(ScaleFields { period, degrees });
crate::snapshot_storage::fields!(MappingFields { id, degrees });
crate::snapshot_storage::fields!(TuningProvenance {
    scala_text,
    keyboard_mapping_text
});
crate::snapshot_storage::fields!(ProvenanceFields {
    scala_text,
    keyboard_mapping_text
});
crate::snapshot_storage::fields!(TuningDefinition {
    id,
    name,
    scale,
    mapping,
    reference_key,
    reference_frequency,
    provenance
});
crate::snapshot_storage::fields!(TuningFields {
    id,
    name,
    scale,
    mapping,
    reference_key,
    reference_frequency,
    provenance
});
crate::snapshot_storage::fields!(KeyboardMapping { id, degrees });
