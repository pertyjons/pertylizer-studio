use super::*;
use crate::owned_patch::jobs::{is_driven, offline_export};
use crate::owned_patch::{GraphRoute, MixPolicy, compile_route};
use perty_project::archive::{self, ArchiveLimits, DecodedArchive};
use std::io::Cursor;

#[test]
fn for_audition_reports_cap_excluded_filter_cutoffs() -> Result<(), Box<dyn std::error::Error>> {
    let source =
        include_bytes!("../../../../../../fixtures/native-projects/subtractive-voice.ptz.zip");
    let DecodedArchive::Native {
        document, assets, ..
    } = archive::decode(&mut Cursor::new(source), ArchiveLimits::DEFAULT)?
    else {
        return Err("native project".into());
    };
    let snapshot = crate::tests::owned_patch_cases::capture(document.into_candidate(), assets);
    let instance = &snapshot.document().data().instruments[0];
    let filter_id = instance
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Filter(_)))
        .map(|n| n.id)
        .ok_or("missing filter")?;
    let (_, host, limits) = offline_export::settings(DeviceSampleRate::DVD_QUALITY)?;
    let graph = compile_route(
        &snapshot,
        GraphRoute::Audition(instance),
        host,
        &limits,
        MixPolicy::FloatHeadroom,
    )?;

    let (table_full, missing_full) = LiveParameterTable::for_audition(
        &snapshot,
        instance,
        &graph,
        DeviceSampleRate::DVD_QUALITY,
        None,
        Some(16),
    );
    assert!(missing_full.is_empty());
    assert!(
        table_full
            .entry(&LiveParameterTarget::filter_cutoff(filter_id))
            .is_some()
    );

    // When the slot cap excludes the filter cutoff, it must be reported in `missing_cutoffs`.
    let (table_capped, missing_capped) = LiveParameterTable::for_audition(
        &snapshot,
        instance,
        &graph,
        DeviceSampleRate::DVD_QUALITY,
        None,
        Some(0),
    );
    assert!(table_capped.is_empty());
    assert_eq!(missing_capped, vec![filter_id]);
    Ok(())
}

#[test]
fn static_live_fields_agree_with_native_edits_and_reads() {
    use perty_project::authoring::{parameter_domains, parameter_fields::FieldChange};
    use perty_project::test_fixtures::module_cases;
    let (data, _) = crate::tests::owned_patch_cases::fixture();
    let mut before = data.instruments[0].patch.graph.nodes[0].clone();
    let mut covered = BTreeSet::new();
    for (kind, saved) in module_cases::serialized_cases() {
        let variant = saved.as_object().unwrap().keys().next().unwrap();
        before.definition = module_cases::defaulted(&kind, &saved);
        for field in parameter_domains::fields(variant) {
            let path = field.path;
            let initial = static_live_value(&before.definition, path);
            assert_eq!(
                initial.is_some(),
                is_live_candidate(&before.definition, path)
                    && !is_driven(&before.definition, path.trim_start_matches('/'))
            );
            let Some(initial) = initial else { continue };
            let (token, expected) = match path {
                "/freeze" if initial.as_f32() == 0. => ("true", 1.0),
                "/freeze" => ("false", 0.0),
                "/cutoff" => ("1735", 1735.0),
                "/pw_reg" => ("819", 0.2),
                _ if initial.as_f32() == 0.375 => ("0.625", 0.625),
                _ => ("0.375", 0.375),
            };
            let mut next = before.clone();
            FieldChange::new(path, token)
                .unwrap()
                .apply(&mut next.definition)
                .unwrap();
            let mut candidate = before.clone();
            let mut edits = Vec::new();
            take_static_live_changes(&mut candidate, &next, |target, value| {
                edits.push((target, value.as_f32()))
            });
            let target = LiveParameterTarget::node_field(&next, path);
            assert_eq!(
                target.cutoff_node().is_some(),
                variant == "filter" && path == "/cutoff"
            );
            assert_eq!(edits, [(target, expected)], "{variant}{path}");
            assert_eq!(candidate, next);
            assert!(covered.insert((variant.clone(), path)));
        }
        for &(path, _) in nodes::bindings(&before.definition) {
            assert!(covered.contains(&(variant.clone(), path)));
        }
    }
    assert_eq!(covered.len(), 27);
}
