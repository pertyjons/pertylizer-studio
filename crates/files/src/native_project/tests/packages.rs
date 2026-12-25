//! Preset and template packages on disk.
use super::*;

#[test]
fn guarded_packages_round_trip_through_disk_and_refuse_owned_paths() {
    use perty_project::{
        authoring::AllocationAuthority,
        editor::ModuleGroup,
        format::package::PackageKind,
        sampling::SourceProvenancePolicy,
        standalone::{
            PackageExportOptions, PresetExportSelection, ProvenanceRedactionCount,
            SelectionReportCount, TemplateGroupSelection, TemplateMetadata,
        },
    };
    let dir = tempfile::tempdir().unwrap();
    let mut files = NativeProjectFiles::guarded(limits(), recovery_root(&dir)).unwrap();
    let project = dir.path().join("Source.ptz.zip");
    fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/native-projects/subtractive-voice.ptz.zip"
        ),
        &project,
    )
    .unwrap();
    let instrument_doc = files.open(path(&project)).unwrap();
    let snapshot = files.snapshot(&instrument_doc).unwrap();
    let instrument = snapshot.document().data().instruments[0].id;
    let (mut candidate, assets) = sample_fixture::fixture();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    let group = batch.allocate().unwrap();
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    let layout = candidate.editor.layouts.last_mut().unwrap();
    let layout_id = layout.id;
    layout.groups.push(ModuleGroup {
        id: group,
        name: "Sampler".into(),
        color: None,
        position: layout.nodes[0].position,
        collapsed: false,
        members: vec![layout.nodes[0].node],
        inputs: vec![],
        outputs: vec![],
    });
    let sampler_doc = files
        .open_detached(LoadedProject::new(candidate, assets).unwrap())
        .unwrap();
    let options = PackageExportOptions {
        provenance: SourceProvenancePolicy::Redact,
        members: FormatReadLimits::DEFAULT,
        redactions: ProvenanceRedactionCount::new(1024),
        selection_report: SelectionReportCount::new(1024),
    };
    let preset = || PackageSelection::Preset(PresetExportSelection::Instrument(instrument));
    let template = || {
        PackageSelection::Template(
            TemplateGroupSelection {
                layout: layout_id,
                group,
                graph: None,
            },
            TemplateMetadata {
                name: "Sampler".into(),
                author_text: None,
                description: None,
                category: None,
                tags: vec![],
                color: None,
            },
        )
    };
    let protected = dir.path().join("native-recovery/illegal.zip");
    for (doc, selection, kind, name) in [
        (&instrument_doc, preset(), PackageKind::Preset, "Preset.zip"),
        (
            &sampler_doc,
            template(),
            PackageKind::Template,
            "Template.zip",
        ),
    ] {
        let expected = files.snapshot(doc).unwrap().revision().expected();
        let target = path(&dir.path().join(name));
        let prepared = files
            .export_package(doc, expected, selection, options, &target)
            .unwrap();
        let restored = files.read_package(&target).unwrap();
        assert_eq!(restored.kind(), kind);
        assert_eq!(
            restored.semantic_digest().unwrap(),
            prepared.image().package().semantic_digest().unwrap()
        );
        if kind == PackageKind::Template {
            assert!(restored.assets().iter().next().is_some());
        }
        assert_eq!(files.snapshot(doc).unwrap().revision().expected(), expected);
    }
    let expected = snapshot.revision().expected();
    for target in [&project, &protected] {
        assert!(
            files
                .export_package(&instrument_doc, expected, preset(), options, &path(target))
                .is_err()
        );
    }
    let previous = dir.path().join("Existing.zip");
    fs::write(&previous, b"External output").unwrap();
    assert!(
        files
            .export_package(
                &instrument_doc,
                expected,
                preset(),
                options,
                &path(&previous)
            )
            .is_err()
    );
    assert_eq!(fs::read(previous).unwrap(), b"External output");
    assert!(files.read_package(&path(&protected)).is_err());
}
