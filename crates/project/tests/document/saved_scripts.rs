//! Saved script history and compilation.
use super::*;

pub(super) fn saved_script_fixture() -> (ProjectCandidate, CanonicalAssets, NodeId) {
    use perty_project::scripts::*;
    let (mut candidate, assets) = fixture();
    let authority = AllocationAuthority::open(candidate.allocation);
    let mut batch = authority.begin();
    let node = mint(&mut batch);
    let state = mint(&mut batch);
    let history = ScriptParameterHistory::empty()
        .reserve([
            ParameterKey::try_from("a".to_owned()).unwrap(),
            ParameterKey::try_from("b".to_owned()).unwrap(),
        ])
        .unwrap();
    candidate.instruments[0].patch.graph.nodes.push(GraphNode {
        id: node,
        description: "Canonical Script identity probe".into(),
        definition: NodeDefinition::Script(ScriptDefinition::new(
            ScriptDomain::Control,
            "param a = 0.2\nparam b = 0.3\nout = a + b"
                .to_owned()
                .into(),
            state,
            perty_project::script_parameters::ScriptParameterState::new(history, Vec::new())
                .unwrap(),
            perty_project::script_bindings::ScriptBindingTable::empty(),
        )),
    });
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets, node)
}
pub(super) fn script_definition(
    candidate: &ProjectCandidate,
    node: NodeId,
) -> &perty_project::scripts::ScriptDefinition {
    match &candidate.instruments[0]
        .patch
        .graph
        .nodes
        .iter()
        .find(|n| n.id == node)
        .unwrap()
        .definition
    {
        NodeDefinition::Script(definition) => definition,
        _ => panic!("fixture node is Script"),
    }
}
pub(super) fn replace_script(
    candidate: &mut ProjectCandidate,
    node: NodeId,
    definition: perty_project::scripts::ScriptDefinition,
) {
    candidate.instruments[0]
        .patch
        .graph
        .nodes
        .iter_mut()
        .find(|n| n.id == node)
        .unwrap()
        .definition = NodeDefinition::Script(definition);
}
pub(super) fn saved_script_definition(
    data: &ProjectCandidate,
    id: NodeId,
) -> &perty_project::scripts::ScriptDefinition {
    for graph in data
        .instruments
        .iter()
        .flat_map(|instrument| [&instrument.patch.graph, &instrument.channel.inserts])
        .chain([&data.master.effects])
        .chain(data.returns.iter().map(|bus| &bus.effects))
    {
        for node in &graph.nodes {
            match &node.definition {
                NodeDefinition::Script(script) if node.id == id => return script,
                NodeDefinition::ModMatrix(matrix) => {
                    if let Some(child) = matrix
                        .slots()
                        .iter()
                        .filter_map(|slot| slot.script.as_ref())
                        .find(|child| child.id() == id)
                    {
                        return child.definition();
                    }
                }
                _ => {}
            }
        }
    }
    panic!("saved Script fixture is absent")
}
// Local/constant-only identity probe, not a general saved Script graph compiler.
pub(super) fn compile_saved_script_probe(
    document: &ProjectDocument,
    node: NodeId,
    compact: perty_engine::ir::NodeId,
) -> Result<
    (
        perty_engine::script::ScriptIdentity,
        perty_engine::script::ScriptProgram,
    ),
    String,
> {
    compile_saved_script_probe_with_provider(document, node, compact, |_| {
        Err("test adapter does not qualify nonconstant Script bindings".to_owned())
    })
}
#[derive(Debug, thiserror::Error)]
pub(super) enum SavedScriptProbeError {
    #[error("MissingProjectSeed")]
    MissingSeed,
    #[error(transparent)]
    Logical(#[from] perty_engine::logical::LogicalIdentityError),
    #[error(transparent)]
    Identity(#[from] perty_engine::script::ScriptIdentityError),
    #[error(transparent)]
    History(#[from] perty_engine::script::ScriptHistoryError),
    #[error(transparent)]
    Quantity(#[from] perty_engine::quantities::QuantityError),
    #[error(transparent)]
    Initial(#[from] perty_engine::script::ScriptInitialValueError),
    #[error("{diagnostics:?}")]
    Diagnostics {
        diagnostics: Vec<perty_script::diag::Diagnostic>,
    },
}

// Immutable saved definition and the exact single compilation used by its consumers.
pub(super) struct PreparedSavedScriptProbe<'a> {
    pub(super) definition: &'a perty_project::scripts::ScriptDefinition,
    pub(super) identity: perty_engine::script::ScriptIdentity,
    pub(super) source: perty_engine::script::PreparedScriptSource,
}
pub(super) fn prepare_saved_script_probe(
    document: &ProjectDocument,
    node: NodeId,
    compact: perty_engine::ir::NodeId,
    rate: perty_engine::quantities::SampleRate,
) -> Result<PreparedSavedScriptProbe<'_>, SavedScriptProbeError> {
    use perty_engine::{
        ir::ParameterId,
        logical::{LogicalNodeIdentity as SoundNode, ProjectNamespace as SoundNamespace},
        script::{
            CanonicalScriptIdentity, ProjectSeed as SoundSeed, ScriptIdentity,
            ScriptParameterHistory as SoundHistory, ScriptParameterName,
            ScriptStateId as SoundState,
        },
    };
    let definition = saved_script_definition(document.data(), node);
    let seed = document
        .data()
        .seed
        .ok_or(SavedScriptProbeError::MissingSeed)?;
    let logical = SoundNode::new(
        SoundNamespace::from_bytes(*document.data().allocation.namespace().as_bytes()),
        node.as_u64(),
    )?;
    let canonical =
        CanonicalScriptIdentity::new(logical, SoundState::new(definition.state().as_u64()))?;
    let rows = definition
        .parameters()
        .entries()
        .iter()
        .map(|entry| {
            Ok((
                ScriptParameterName::try_from(entry.name.as_str().to_owned())?,
                ParameterId::new(entry.id.as_u16()),
            ))
        })
        .collect::<Result<Vec<_>, perty_engine::script::ScriptHistoryError>>()?;
    let next = definition
        .parameters()
        .next()
        .map(|id| ParameterId::new(id.as_u16()));
    let history = SoundHistory::new(next, rows)?;
    let identity = ScriptIdentity::new_canonical_with_history(
        compact,
        canonical,
        SoundSeed::new(seed.as_u64()),
        history,
    );
    use perty_project::scripts::ScriptDomain;
    let prepared = match definition.domain() {
        ScriptDomain::Control => {
            perty_engine::script::PreparedScriptSource::control(definition.source().as_str(), rate)
        }
        ScriptDomain::AudioMono => perty_engine::script::PreparedScriptSource::audio(
            definition.source().as_str(),
            rate,
            perty_engine::quantities::ChannelLayout::Mono,
        ),
        ScriptDomain::AudioStereo => perty_engine::script::PreparedScriptSource::audio(
            definition.source().as_str(),
            rate,
            perty_engine::quantities::ChannelLayout::Stereo,
        ),
    }
    .map_err(|diagnostics| SavedScriptProbeError::Diagnostics { diagnostics })?;
    Ok(PreparedSavedScriptProbe {
        definition,
        identity,
        source: prepared,
    })
}
pub(super) fn apply_saved_script_values(
    definition: &perty_project::scripts::ScriptDefinition,
    program: perty_engine::script::ScriptProgram,
) -> Result<perty_engine::script::ScriptProgram, SavedScriptProbeError> {
    let values = program
        .parameters()
        .iter()
        .filter_map(|parameter| {
            definition
                .parameter_state()
                .value(perty_project::scripts::ScriptParameterId::new(
                    parameter.id.as_raw(),
                ))
                .map(|value| {
                    perty_engine::quantities::ParameterValue::new(value.as_f32())
                        .map(|value| (parameter.id, value))
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(program.with_initial_values(&values)?)
}
// Test resolver injection preserves the exact prepared inputs and identity/value path.
pub(super) fn compile_saved_script_probe_with_provider(
    document: &ProjectDocument,
    node: NodeId,
    compact: perty_engine::ir::NodeId,
    mut resolve: impl FnMut(
        &perty_project::script_bindings::ScriptBindingTarget,
    ) -> Result<perty_engine::logical::LogicalScriptSource, String>,
) -> Result<
    (
        perty_engine::script::ScriptIdentity,
        perty_engine::script::ScriptProgram,
    ),
    String,
> {
    let PreparedSavedScriptProbe {
        definition,
        mut identity,
        source: prepared,
    } = prepare_saved_script_probe(
        document,
        node,
        compact,
        perty_engine::quantities::SampleRate::new(48_000.0).unwrap(),
    )
    .map_err(|error| error.to_string())?;
    let rows = definition
        .bindings()
        .resolve_compiled_modules(prepared.inputs())
        .map_err(|error| {
            if let perty_project::script_bindings::ScriptBindingError::MissingSelector {
                selector,
            } = &error
            {
                let input = perty_script::compile::SourceInput::Module {
                    module: selector.module().as_str().to_owned(),
                    instance: selector.instance().as_u32(),
                    member: selector.member().as_str().to_owned(),
                };
                format!(
                    "Script {node}, source {:?}: {error}",
                    prepared.input_span(&input)
                )
            } else {
                error.to_string()
            }
        })?;
    let mut bindings = Vec::new();
    let mut logical_bindings = Vec::new();
    for row in rows {
        if let perty_project::script_bindings::ScriptBindingTarget::Constant(value) = row.target {
            bindings.push(perty_engine::script::ScriptBinding {
                input: row.input.clone(),
                source: perty_engine::script::ScriptSource::Constant(
                    perty_engine::quantities::ParameterValue::new(value.as_f32()).unwrap(),
                ),
            });
        } else {
            logical_bindings.push(perty_engine::logical::LogicalScriptBinding {
                input: row.input.clone(),
                source: resolve(row.target).map_err(|error| {
                    format!(
                        "Script {node}, source {:?}: {error}",
                        prepared.input_span(row.input)
                    )
                })?,
            });
        }
    }
    let program = prepared
        .bind_with_logical(&mut identity, &bindings, &logical_bindings)
        .map_err(|diagnostics| format!("{diagnostics:?}"))?;
    let program =
        apply_saved_script_values(definition, program).map_err(|error| error.to_string())?;
    Ok((identity, program))
}
#[test]
fn saved_script_history_survives_source_edit_reload_and_actual_core_recompilation() {
    use perty_project::{authoring::script::ScriptAuthoringAuthority, scripts::ScriptParameterId};
    let (candidate, assets, node) = saved_script_fixture();
    let document = candidate.validate(&assets).unwrap();
    let definition = script_definition(document.data(), node);
    document
        .identity_table()
        .unwrap()
        .require_owner(
            definition.state(),
            EntityOwner::Entity(EntityIdentity::of(node)),
        )
        .unwrap();
    let owner = LogicalNodeIdentity::new(document.data().allocation.namespace(), node);
    let mut authority = ScriptAuthoringAuthority::open(owner, definition);
    let original = serde_json::to_vec(&document).unwrap();
    let (_, first) =
        compile_saved_script_probe(&document, node, perty_engine::ir::NodeId::FIRST).unwrap();
    assert_eq!(
        first
            .parameters()
            .iter()
            .map(|p| p.id.as_raw())
            .collect::<Vec<_>>(),
        vec![0, 1]
    );
    let edit = authority
        .stage_source(
            owner,
            definition,
            "param b = 0.4\nparam c = 0.5\nout = b + c"
                .to_owned()
                .into(),
            [
                ParameterKey::try_from("b".to_owned()).unwrap(),
                ParameterKey::try_from("c".to_owned()).unwrap(),
            ],
        )
        .unwrap();
    assert_eq!(authority.history(), definition.parameters());
    let mut edited = document.candidate();
    replace_script(&mut edited, node, edit.candidate().clone());
    let edited = edited.validate(&assets).unwrap();
    edit.commit(&mut authority).unwrap();
    let encoded = serde_json::to_vec(&edited).unwrap();
    let restored = serde_json::from_slice::<ProjectCandidate>(&encoded)
        .unwrap()
        .validate(&assets)
        .unwrap();
    assert_eq!(restored, edited);
    let (identity, program) =
        compile_saved_script_probe(&restored, node, perty_engine::ir::NodeId::new(u32::MAX))
            .unwrap();
    assert_eq!(
        program
            .parameters()
            .iter()
            .map(|p| p.id.as_raw())
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(program.canonical_identity(), first.canonical_identity());
    assert_eq!(
        identity
            .parameter_history()
            .entries()
            .map(|(name, id)| (name.as_str().to_owned(), id.as_raw()))
            .collect::<Vec<_>>(),
        vec![("a".into(), 0), ("b".into(), 1), ("c".into(), 2)]
    );
    assert_eq!(
        script_definition(restored.data(), node)
            .parameters()
            .get(&ParameterKey::try_from("a".to_owned()).unwrap()),
        Some(ScriptParameterId::new(0))
    );
    assert_eq!(serde_json::to_vec(&restored).unwrap(), encoded);
    assert_eq!(serde_json::to_vec(&document).unwrap(), original);
}
#[test]
fn editing_only_script_failures_preserve_saved_history_and_never_allocate_on_compile() {
    let (candidate, assets, node) = saved_script_fixture();
    let document = candidate.validate(&assets).unwrap();
    let before = serde_json::to_vec(&document).unwrap();
    let definition = script_definition(document.data(), node);
    for source in [
        "param unreserved = 0.2\nout = unreserved".to_owned(),
        "out = missing".to_owned(),
        "out = ".to_owned(),
        " ".repeat(perty_script::MAX_SOURCE_LEN + 1),
    ] {
        let mut edited = document.candidate();
        let content = definition.stage_source(source.into(), []).unwrap();
        replace_script(&mut edited, node, content);
        let edited = edited.validate(&assets).unwrap();
        let saved = serde_json::to_vec(&edited).unwrap();
        let restored = serde_json::from_slice::<ProjectCandidate>(&saved)
            .unwrap()
            .validate(&assets)
            .unwrap();
        let error = compile_saved_script_probe(&restored, node, perty_engine::ir::NodeId::FIRST)
            .unwrap_err();
        assert!(!error.is_empty());
        assert_eq!(
            script_definition(restored.data(), node).parameters(),
            definition.parameters()
        );
        assert_eq!(serde_json::to_vec(&restored).unwrap(), saved);
    }
    assert_eq!(serde_json::to_vec(&document).unwrap(), before);
}
#[test]
fn script_state_entities_are_owned_unique_and_inside_the_global_allocation_bound() {
    let (candidate, assets, node) = saved_script_fixture();
    let original = candidate.clone().validate(&assets).unwrap();
    let mut duplicate = candidate.clone();
    let duplicate_node = duplicate.instruments[0]
        .patch
        .graph
        .nodes
        .iter_mut()
        .find(|n| n.id != node)
        .unwrap();
    duplicate_node.definition = NodeDefinition::Script(script_definition(&candidate, node).clone());
    let state = script_definition(&candidate, node).state();
    assert!(
        matches!(duplicate.validate(&assets), Err(DocumentError::Identity(IdentityTableError::Duplicate {first,second})) if first==EntityIdentity::of(state) && second==EntityIdentity::of(state))
    );
    let definition = script_definition(&candidate, node).clone();
    let mut beyond = candidate;
    replace_script(
        &mut beyond,
        node,
        perty_project::scripts::ScriptDefinition::new(
            definition.domain(),
            definition.source().clone(),
            perty_project::identity::ScriptStateId::try_from(u64::MAX).unwrap(),
            perty_project::script_parameters::ScriptParameterState::new(
                definition.parameters().clone(),
                Vec::new(),
            )
            .unwrap(),
            perty_project::script_bindings::ScriptBindingTable::empty(),
        ),
    );
    assert!(
        matches!(beyond.validate(&assets), Err(DocumentError::Identity(IdentityTableError::BeyondHighWater(id))) if id==EntityIdentity::of(perty_project::identity::ScriptStateId::try_from(u64::MAX).unwrap()))
    );
    assert_eq!(
        original.identity_table().unwrap().namespace(),
        original.data().allocation.namespace()
    );
}

#[test]
fn explicit_script_commit_reserves_names_before_runtime_failure_and_preserves_them_on_undo() {
    use perty_project::authoring::script::ScriptAuthoringAuthority;
    let (candidate, assets, node) = saved_script_fixture();
    let original = candidate.validate(&assets).unwrap();
    let definition = script_definition(original.data(), node);
    let owner = LogicalNodeIdentity::new(original.data().allocation.namespace(), node);
    let mut authority = ScriptAuthoringAuthority::open(owner, definition);
    let edit = authority
        .stage_source(
            owner,
            definition,
            "param d = 0.4\nout = missing".to_owned().into(),
            [ParameterKey::try_from("d".to_owned()).unwrap()],
        )
        .unwrap();
    let mut candidate = original.candidate();
    replace_script(&mut candidate, node, edit.candidate().clone());
    let edited = candidate.validate(&assets).unwrap();
    edit.commit(&mut authority).unwrap();
    let before = serde_json::to_vec(&edited).unwrap();
    let floor = authority.history().clone();
    assert!(compile_saved_script_probe(&edited, node, perty_engine::ir::NodeId::FIRST).is_err());
    assert_eq!(serde_json::to_vec(&edited).unwrap(), before);
    assert_eq!(authority.history(), &floor);
    let undo = authority.stage_restore(owner, definition).unwrap();
    let mut candidate = edited.candidate();
    replace_script(&mut candidate, node, undo.candidate().clone());
    let undone = candidate.validate(&assets).unwrap();
    undo.commit(&mut authority).unwrap();
    let (_, program) =
        compile_saved_script_probe(&undone, node, perty_engine::ir::NodeId::FIRST).unwrap();
    assert_eq!(
        program
            .parameters()
            .iter()
            .map(|p| p.id.as_raw())
            .collect::<Vec<_>>(),
        vec![0, 1]
    );
    assert_eq!(script_definition(undone.data(), node).parameters(), &floor);
    let definition = script_definition(undone.data(), node);
    let fix = authority
        .stage_source(
            owner,
            definition,
            "param d = 0.4\nout = d".to_owned().into(),
            [],
        )
        .unwrap();
    let mut candidate = undone.candidate();
    replace_script(&mut candidate, node, fix.candidate().clone());
    let fixed = candidate.validate(&assets).unwrap();
    fix.commit(&mut authority).unwrap();
    let (_, program) =
        compile_saved_script_probe(&fixed, node, perty_engine::ir::NodeId::new(7)).unwrap();
    assert_eq!(program.parameters()[0].id.as_raw(), 2);
    assert_eq!(authority.history(), &floor);
}

#[test]
fn saved_script_domain_and_audio_layout_survive_reload_into_the_core_compiler() {
    use perty_project::scripts::{ScriptDefinition, ScriptDomain};
    for domain in [
        ScriptDomain::Control,
        ScriptDomain::AudioMono,
        ScriptDomain::AudioStereo,
    ] {
        let (mut candidate, assets, node) = saved_script_fixture();
        let definition = script_definition(&candidate, node);
        let source = if domain == ScriptDomain::AudioStereo {
            format!(
                "{}\nout.right = 0.25",
                definition.source().as_str().replace("out =", "out.left =")
            )
        } else {
            definition.source().as_str().to_owned()
        };
        let changed = ScriptDefinition::new(
            domain,
            source.into(),
            definition.state(),
            perty_project::script_parameters::ScriptParameterState::new(
                definition.parameters().clone(),
                Vec::new(),
            )
            .unwrap(),
            perty_project::script_bindings::ScriptBindingTable::empty(),
        );
        replace_script(&mut candidate, node, changed);
        let validated = candidate.validate(&assets).unwrap();
        let restored =
            serde_json::from_slice::<ProjectCandidate>(&serde_json::to_vec(&validated).unwrap())
                .unwrap()
                .validate(&assets)
                .unwrap();
        let (_, program) =
            compile_saved_script_probe(&restored, node, perty_engine::ir::NodeId::new(10)).unwrap();
        use perty_engine::{quantities::ChannelLayout, script::ScriptDomain as CoreDomain};
        let expected = match domain {
            ScriptDomain::Control => CoreDomain::Control,
            ScriptDomain::AudioMono => CoreDomain::Audio(ChannelLayout::Mono),
            ScriptDomain::AudioStereo => CoreDomain::Audio(ChannelLayout::Stereo),
        };
        assert_eq!(program.domain(), expected);
        assert_eq!(
            program
                .parameters()
                .iter()
                .map(|p| p.id.as_raw())
                .collect::<Vec<_>>(),
            vec![0, 1]
        );
    }
}
