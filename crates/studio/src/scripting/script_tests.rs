//! Script declarations, bindings and their controls on a project document.
use crate::{document::Error, song::Song};
use pert_ui::{KeyCode, SemanticValue, Viewport, testing::Driver};
use perty_project::{
    authoring::{operations::*, presentation::filter, save::prepare_fresh_project_root},
    automation::{AbsoluteTarget, ProjectAutomationLane, TargetOwner},
    graph::{GraphNode, NodeDefinition},
    identity::{GraphId, NodeId, ProjectNamespace},
    mod_matrix::ModulationParameterLayer,
    script_bindings::*,
    script_parameters::ScriptParameterState,
    scripts::{ScriptDefinition, ScriptDomain},
    values::ParameterKey,
};
use perty_script::{CompileOptions, CompiledProgram};

pub(crate) const DEPTH: &str = "param depth = 0.5 [0, 1] \"Depth\"";
pub(crate) const OFFSET: &str = "param offset = 0 [-1, 1] \"Offset\"";

fn source(reversed: bool) -> String {
    let (first, second) = if reversed {
        (OFFSET, DEPTH)
    } else {
        (DEPTH, OFFSET)
    };
    format!("{first}\n{second}\nsrc cut = flt-1.cutoff\nout1 = cut * depth + offset")
}

fn compile(text: &str) -> Result<CompiledProgram, Error> {
    let (program, diagnostics) = perty_script::compile(
        text,
        &CompileOptions {
            control_ports: true,
            ..CompileOptions::default()
        },
    );
    program.ok_or_else(|| format!("YAMS compilation failed: {diagnostics:?}").into())
}

pub(crate) fn key(name: &str) -> Result<ParameterKey, Error> {
    Ok(ParameterKey::try_from(name.to_owned())?)
}

fn names(program: &CompiledProgram) -> Result<Vec<ParameterKey>, Error> {
    program.params.iter().map(|p| key(p.name())).collect()
}

/// A master chain whose Script reads the Filter before it. An automation lane
/// targets the Script's depth.
pub(crate) struct Project {
    pub song: Song,
    graph: GraphId,
    filter: NodeId,
    pub script: NodeId,
}

impl Project {
    fn new() -> Result<Self, Error> {
        Self::with(source(false))
    }

    pub(crate) fn with(text: String) -> Result<Self, Error> {
        let mut root =
            prepare_fresh_project_root(ProjectNamespace::from_bytes(*b"studio demo root"))?;
        let filter = root.allocation.allocate()?;
        let script = root.allocation.allocate()?;
        let cutoff = key("cutoff")?;
        let table = ScriptBindingTable::new(vec![ScriptBinding {
            selector: ScriptModuleSelector::new(
                key("flt")?,
                ScriptModuleInstance::new(1),
                cutoff.clone(),
            )?,
            target: ScriptBindingTarget::Parameter {
                address: ScriptParameterAddress::Native {
                    node: filter,
                    parameter: cutoff,
                },
                layer: ModulationParameterLayer::Base,
                representation: ScriptParameterRepresentation::Physical,
            },
        }])?;
        let state = ScriptParameterState::empty().reserve(names(&compile(&text)?)?)?;
        let depth = state.history().get(&key("depth")?).ok_or("missing depth")?;
        let definition = ScriptDefinition::new(
            ScriptDomain::Control,
            text.into(),
            root.allocation.allocate()?,
            state,
            table,
        );
        let master = &mut root.candidate.master;
        let graph = master.effects.id;
        master.effects.nodes.extend([
            GraphNode {
                id: filter,
                description: "Filter".into(),
                definition: NodeDefinition::Filter(filter::creation_preset()?),
            },
            GraphNode {
                id: script,
                description: "YAMS Script".into(),
                definition: NodeDefinition::Script(definition),
            },
        ]);
        master.effect_order.extend([filter, script]);
        root.candidate.automation.push(ProjectAutomationLane {
            id: root.allocation.allocate()?,
            target: AbsoluteTarget {
                owner: TargetOwner::Node(script),
                parameter: depth.into(),
            },
            points: vec![],
        });
        root.candidate.allocation = root.allocation.candidate_snapshot(&root.authority)?;
        Ok(Self {
            song: Song::of(root.candidate)?,
            graph,
            filter,
            script,
        })
    }

    pub(crate) fn definition(&self, id: NodeId) -> Result<NodeDefinition, Error> {
        let snapshot = self.song.core.snapshot();
        Ok(snapshot
            .document()
            .dsp_graph(self.graph)
            .ok_or("missing graph")?
            .nodes
            .iter()
            .find(|n| n.id == id)
            .ok_or("missing node")?
            .definition
            .clone())
    }

    pub(crate) fn script(&self, id: NodeId) -> Result<ScriptDefinition, Error> {
        match self.definition(id)? {
            NodeDefinition::Script(script) => Ok(script),
            _ => Err("missing Script".into()),
        }
    }

    fn cutoff(&self) -> Result<f32, Error> {
        match self.definition(self.filter)? {
            NodeDefinition::Filter(f) => Ok(f.cutoff.as_hertz().as_f32()),
            _ => Err("missing Filter".into()),
        }
    }

    fn write(&mut self, node: NodeId, path: &str, token: &str) -> Result<(), Error> {
        let expected = self.song.core.snapshot().revision().expected();
        self.song.write_field_json(expected, node, path, token)
    }

    fn reorder(&mut self) -> Result<(), Error> {
        let text = source(true);
        let reserve_names = names(&compile(&text)?)?;
        self.song.apply(ProjectOperation::SetScriptSource {
            graph: GraphTarget::Existing(self.graph),
            node: NodeTarget::Existing(self.script),
            source: text.into(),
            reserve_names,
        })
    }

    fn targeted(&self, node: NodeId, name: &str) -> Result<bool, Error> {
        let parameter = self
            .script(node)?
            .parameters()
            .get(&key(name)?)
            .ok_or("missing reservation")?;
        let snapshot = self.song.core.snapshot();
        Ok(snapshot.document().data().automation.iter().any(|lane| {
            lane.target.owner == TargetOwner::Node(node)
                && lane.target.parameter == parameter.into()
        }))
    }
}

#[test]
fn master_effect_dials_keep_live_preview() -> Result<(), Error> {
    let mut project = Project::new()?;
    project.song.dial_preview = Some(std::rc::Rc::new(|_, _, _| {}));
    assert!(
        project
            .song
            .patch_preview(project.filter, "/cutoff")
            .is_some()
    );
    let id = project
        .script(project.script)?
        .parameters()
        .get(&key("depth")?)
        .ok_or("depth")?
        .as_u16();
    let preview = |path: &str| project.song.patch_preview(project.script, path).is_some();
    assert!(preview(&format!("/parameters/{id}")));
    assert!(!preview(&format!("/parameters/0{id}")));
    assert!(!preview("/parameters/65535"));
    assert!(!preview("/cutoff"));
    Ok(())
}

#[test]
fn two_scripts_can_own_the_same_local_parameter_id() -> Result<(), Error> {
    let mut project = Project::new()?;
    let name = key("depth")?;
    let local = project
        .script(project.script)?
        .parameters()
        .get(&name)
        .ok_or("missing depth")?;
    project.song.apply(ProjectOperation::AddNode {
        graph: GraphTarget::Existing(project.graph),
        draft: NodeDraft {
            description: "Second Script".into(),
            factory: NativeNodeFactory::Script {
                domain: ScriptDomain::Control,
                source: "param depth = 0.0\nout1 = depth".to_owned().into(),
                reserve_names: vec![name.clone()],
            },
        },
    })?;
    let snapshot = project.song.core.snapshot();
    let second = snapshot
        .document()
        .data()
        .master
        .effects
        .nodes
        .iter()
        .find(|n| n.description == "Second Script")
        .ok_or("missing second Script")?
        .id;
    let path = format!("/parameters/{}", local.as_u16());
    project.write(second, &path, "0.3")?;
    assert!(!project.targeted(second, "depth")?);
    let edited = project.script(second)?;
    assert_eq!(edited.parameters().get(&name), Some(local));
    let stored = edited.parameter_state().value(local).ok_or("no value")?;
    assert_eq!(stored.as_f32(), 0.3);
    let first = project.script(project.script)?;
    assert!(first.parameter_state().value(local).is_none());
    Ok(())
}

#[test]
fn project_edits_preserve_script_targets_and_other_overrides() -> Result<(), Error> {
    let mut project = Project::new()?;
    let (filter, script) = (project.filter, project.script);
    for hz in 1200_u16..=1234 {
        project.write(filter, "/cutoff", &format!("{hz}.0"))?;
    }
    assert_eq!(project.cutoff()?, 1234.0);
    assert!(project.write(filter, "/cutoff", "-1.0").is_err());
    assert_eq!(project.cutoff()?, 1234.0);

    let original = project.script(script)?;
    for (name, token) in [("depth", "0.75"), ("offset", "-0.25")] {
        let id = original.parameters().get(&key(name)?).ok_or("id")?;
        project.write(script, &format!("/parameters/{}", id.as_u16()), token)?;
    }
    project.reorder()?;
    let edited = project.script(script)?;
    assert_eq!(original.parameters(), edited.parameters());
    assert_eq!(original.bindings(), edited.bindings());
    assert!(project.targeted(script, "depth")?);
    assert!(!project.targeted(script, "offset")?);
    let program = compile(edited.source().as_str())?;
    assert_eq!(
        program.params.first().ok_or("declaration")?.name(),
        "offset"
    );
    let resolved = edited
        .bindings()
        .resolve_compiled_modules(&program.inputs)?;
    assert_eq!(resolved.len(), 1);
    for (name, expected) in [("depth", 0.75), ("offset", -0.25)] {
        let id = edited.parameters().get(&key(name)?).ok_or("id")?;
        let stored = edited.parameter_state().value(id).ok_or("override")?;
        assert_eq!(stored.as_f32(), expected);
    }
    Ok(())
}

/// The Script's dials stay with their parameters, not with their position.
#[test]
fn script_controls_follow_their_parameters_through_declaration_order() -> Result<(), Error> {
    let mut project = Project::new()?;
    let script = project.script;
    let depth = project
        .script(script)?
        .parameters()
        .get(&key("depth")?)
        .ok_or("depth")?;
    let row = format!("node-{}/parameters/{}", script.as_u64(), depth.as_u16());
    project.write(script, &format!("/parameters/{}", depth.as_u16()), "0.25")?;
    for reversed in [false, true] {
        if reversed {
            project.reorder()?;
        }
        let song = Song::of(project.song.core.snapshot().document().data().clone())?;
        let mut ui = crate::test_runtime();
        ui.set_viewport(Viewport::new(1280., 1000., 1.)?)?;
        let root = crate::app::mount_workspace(&mut ui, song)?;
        let tabs = ui.find_descendant(&root, "views")?.ok_or("tabs")?;
        ui.reveal_child(&tabs, "parameters")?;
        Driver::new(&mut ui).settle().map_err(|e| e.to_string())?;
        let tree = ui
            .find_descendant(&root, "project-parameters-tree")?
            .ok_or("tree")?;
        let node = ui
            .find(&tree, &[&format!("node-{}", script.as_u64())])?
            .ok_or("Script row")?;
        Driver::new(&mut ui)
            .click(&node)
            .map_err(|e| e.to_string())?;
        ui.focus(&tree)?;
        Driver::new(&mut ui)
            .key(KeyCode::ArrowRight)
            .map_err(|e| e.to_string())?;
        let entry = ui.find(&tree, &[&row])?.ok_or("depth row")?;
        let value = ui.find_descendant(&entry, "value")?.ok_or("depth value")?;
        assert_eq!(
            Driver::new(&mut ui)
                .semantics(&value)
                .map_err(|e| e.to_string())?
                .value,
            Some(SemanticValue::Text("0.25".into()))
        );
    }
    Ok(())
}
