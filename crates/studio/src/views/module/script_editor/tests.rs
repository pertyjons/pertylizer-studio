use super::*;
use perty_project::values::ParameterKey;

/// A reference to an LFO's output or rate is proposed; one to its
/// waveform choice or retrigger switch is not.
#[test]
fn only_bindable_targets_are_proposed() -> Result<(), Error> {
    let mut project = crate::song::Song::fixture()?;
    let graph = &mut project["instruments"][0]["patch"]["graph"];
    let lfo = perty_project::authoring::presentation::lfo::creation_preset()
        .map_err(|e| format!("LFO preset: {e:?}"))?;
    graph["nodes"]
        .as_array_mut()
        .ok_or("nodes")?
        .push(serde_json::json!({"id": "60", "description": "", "definition": {"lfo": lfo}}));
    let graph: GraphDefinition = serde_json::from_value(graph.clone())?;
    let names = PatchNames::new(&graph.nodes)?;
    let script: NodeId = serde_json::from_value(serde_json::json!("99"))?;
    let offers = offers(&graph, script, &names)?;
    let proposed = |member: &str| -> Result<bool, Error> {
        let selector = ScriptModuleSelector::new(
            ParameterKey::try_from("lfo".to_owned())?,
            perty_project::script_bindings::ScriptModuleInstance::new(1),
            ParameterKey::try_from(member.to_owned())?,
        )?;
        Ok(offered(&graph, script, &selector, &offers).is_some())
    };
    assert!(proposed("out")?);
    assert!(proposed("rate")?);
    assert!(!proposed("waveform")?);
    assert!(!proposed("retrigger")?);
    let addresses = completion::addresses(&graph, &offers)?;
    use perty_script::completion::{Cursor, Dialect, complete};
    let source = "src v = lfo-1.";
    let members = complete(
        Cursor::new(source, source.len())?,
        Dialect::Control,
        &addresses,
    )
    .items;
    assert!(members.iter().any(|item| item.text == "rate"));
    assert!(members.iter().any(|item| item.text == "out"));
    for member in members {
        assert!(proposed(&member.text)?, "{}", member.text);
    }
    Ok(())
}

/// The actual suggestion must provide Hz to a running control Script.
/// Connecting the fixture directly keeps this independent of Script socket UI.
#[test]
fn filter_proposal_reads_physical_hertz_in_an_active_script() -> Result<(), Error> {
    use perty_core::{midi::MidiNote, units::DeviceSampleRate};
    use perty_project::{
        authoring::operations::{
            GraphEdit, GraphTarget, NativeNodeFactory, NodeDraft, ProjectOperation,
        },
        script_bindings::ScriptParameterRepresentation,
        scripts::ScriptDomain,
    };
    use perty_render::owned_patch::jobs::audition::{Audition, LiveControls};
    let mut song = crate::song::Song::connection_lab()?;
    let cable = song.case.take().ok_or("cable")?.cable;
    song.connect(cable.clone())?;
    let source = "src cut = flt-1.cutoff\nout1 = -cut / 2400";
    song.apply(ProjectOperation::AddNode {
        graph: GraphTarget::Existing(cable.graph),
        draft: NodeDraft {
            description: String::new(),
            factory: NativeNodeFactory::Script {
                domain: ScriptDomain::Control,
                source: source.to_owned().into(),
                reserve_names: vec![],
            },
        },
    })?;
    let snapshot = song.core.snapshot();
    let instrument = &snapshot.document().data().instruments[0];
    let graph = &instrument.patch.graph;
    let id = graph
        .nodes
        .iter()
        .find(|n| matches!(n.definition, NodeDefinition::Script(_)))
        .ok_or("script")?
        .id;
    let mut cv = cable;
    cv.from.node = id;
    cv.to.node = graph
        .edges
        .iter()
        .find(|e| e.to.port.as_str() == "cv")
        .ok_or("amp")?
        .to
        .node;
    cv.to.port = "cv".to_owned().try_into()?;
    song.apply(ProjectOperation::Graph(GraphEdit::Connect(cv)))?;
    let selector = script::check(ScriptDomain::Control, source)
        .references
        .pop()
        .ok_or("selector")?;
    let names = PatchNames::new(&graph.nodes)?;
    let choices = offers(graph, id, &names)?;
    let proposed = offered(graph, id, &selector, &choices).ok_or("proposal")?;
    let mut render = |binding: ScriptBindingTarget| -> Result<Vec<u32>, Error> {
        let snapshot = song.core.snapshot();
        let graph = &snapshot.document().data().instruments[0].patch.graph;
        let script = graph.nodes.iter().find(|n| n.id == id).ok_or("script")?;
        let NodeDefinition::Script(def) = &script.definition else {
            return Err("script type".into());
        };
        for edit in script::operations(
            graph,
            id,
            def,
            source,
            &Bindings::from([(selector.clone(), binding)]),
        )? {
            song.apply(edit)?;
        }
        let mut voice = Audition::prepare(
            &song.core.snapshot(),
            instrument.id,
            MidiNote::A4,
            DeviceSampleRate::DVD_QUALITY,
            LiveControls::On,
        )?;
        voice.press()?;
        let mut samples = vec![0.; 4096];
        for block in samples.as_chunks_mut::<512>().0 {
            voice.render(block)?;
        }
        Ok(samples.into_iter().map(f32::to_bits).collect())
    };
    let actual = render(proposed.clone())?;
    assert_eq!(
        actual,
        render(ScriptBindingTarget::Constant(1200.0_f32.try_into()?))?
    );
    assert_ne!(
        actual,
        render(ScriptBindingTarget::Constant(0.0_f32.try_into()?))?
    );
    let mut old = proposed;
    let ScriptBindingTarget::Parameter { representation, .. } = &mut old else {
        return Err("field".into());
    };
    assert_eq!(*representation, ScriptParameterRepresentation::Physical);
    *representation = ScriptParameterRepresentation::NormalizedDescriptor;
    let error = render(old).expect_err("normalized binding must still fail");
    assert!(
        error
            .to_string()
            .contains("normalized descriptor script parameter"),
        "{error}"
    );
    Ok(())
}

#[test]
fn parameter_menu_excludes_pitch_aliases_and_unreadable_dials() -> Result<(), Error> {
    let song = crate::song::Song::connection_lab()?;
    let snapshot = song.core.snapshot();
    let graph = &snapshot.document().data().instruments[0].patch.graph;
    let choices = offers(
        graph,
        NodeId::try_from(99)?,
        &PatchNames::new(&graph.nodes)?,
    )?;
    for node in &graph.nodes {
        let expected = match node.definition {
            NodeDefinition::Oscillator(_) => ["level", "pulse_width", "unison_detune"],
            NodeDefinition::Filter(_) => ["cutoff", "drive", "resonance"],
            _ => continue,
        };
        let keys = choices
            .iter()
            .filter_map(|offer| match &offer.target {
                ScriptBindingTarget::Parameter {
                    address:
                        ScriptParameterAddress::Native {
                            node: id,
                            parameter,
                        },
                    ..
                } if *id == node.id => Some(parameter.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        for key in expected {
            assert_eq!(
                keys.iter().filter(|other| **other == key).count(),
                1,
                "{key}"
            );
        }
        assert!(
            !keys.iter().any(|key| ["pitch", "waveform"].contains(key)),
            "{keys:?}"
        );
    }
    Ok(())
}
