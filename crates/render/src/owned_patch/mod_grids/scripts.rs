//! Compiles Control YAMS scripts hosted inside a Mod Grid at `ExecutionScope::Global`.
use super::*;
use crate::owned_patch::scripts as patch_scripts;
use perty_engine::{
    ir::SignalDomain,
    quantities::{ParameterValue, SampleRate},
    script::{
        CanonicalScriptIdentity, PreparedScriptSource, ScriptBinding, ScriptIdentity,
        ScriptProgram, ScriptSource, ScriptStateId,
    },
};
use perty_project::{
    mod_grid::unsupported_script_input,
    scripts::{ScriptDefinition, ScriptDomain},
};
use perty_script::{compile::SourceInput, symbols};

/// Global transport/controller shared sources lazily materialized for Mod Grid scripts.
pub(super) type GlobalShared = BTreeMap<patch_scripts::SharedSource, CoreNode>;

const CONTROL_IN_PORTS: [&str; 4] = ["in1", "in2", "in3", "in4"];

/// A hosted Control YAMS script whose source has been compiled and validated for Mod Grid use,
/// prior to graph-level dependency ordering and input binding.
pub(super) struct PreparedModScript<'a> {
    pub node: &'a ModGridNode,
    pub def: &'a ScriptDefinition,
    pub prepared: PreparedScriptSource,
    /// Which of `in1..in4` the script actually reads in its compiled source.
    pub consumed_ports: [bool; 4],
}

impl PreparedModScript<'_> {
    pub(super) fn consumes_port(&self, port: &str) -> bool {
        CONTROL_IN_PORTS
            .iter()
            .position(|name| *name == port)
            .is_some_and(|idx| self.consumed_ports[idx])
    }
}

/// Context shared across all hosted Control YAMS scripts bound in one Mod Grid run.
pub(super) struct ScriptEmitContext<'a> {
    pub snapshot: &'a ProjectSnapshot,
    pub candidate: &'a ModGridCandidate,
    pub assigned_track: Option<TrackId>,
    pub is_song: bool,
    pub local_nodes: &'a [LocalNode],
}

/// A bound Mod Grid Control Script together with the helper nodes it needs committed to the IR.
pub(super) struct CompiledModScript {
    pub program: ScriptProgram,
    pub runs_ahead: bool,
    pub incoming: Vec<NodeId>,
    pub new_shared: Vec<(patch_scripts::SharedSource, CoreNode, IrNodeKind)>,
}

/// Compile and validate one hosted Control YAMS script's source before dependency ordering.
pub(super) fn prepare_hosted_script<'a>(
    node: &'a ModGridNode,
    def: &'a ScriptDefinition,
    rate: SampleRate,
) -> Lowered<PreparedModScript<'a>> {
    if def.domain() != ScriptDomain::Control {
        return Err(ModGridRefusal::ModuleKind.into());
    }
    let prepared =
        patch_scripts::prepare_source(node.id, def, rate, patch_scripts::ScriptPlace::Module)?;
    let mut consumed_ports = [false; 4];
    for input in prepared.inputs() {
        if let Some(reason) = unsupported_script_input(input) {
            return Err(ModGridRefusal::ScriptInput(reason.into()).into());
        }
        if let SourceInput::ControlIn(index) = input
            && let Some(slot) = consumed_ports.get_mut(usize::from(*index))
        {
            *slot = true;
        }
    }
    Ok(PreparedModScript {
        node,
        def,
        prepared,
        consumed_ports,
    })
}

fn shared_node(
    source: patch_scripts::SharedSource,
    snapshot: &ProjectSnapshot,
    next: &mut u32,
    shared: &GlobalShared,
    staged: &mut Vec<(patch_scripts::SharedSource, CoreNode, IrNodeKind)>,
) -> Lowered<CoreNode> {
    if let Some(&id) = shared.get(&source) {
        return Ok(id);
    }
    if let Some(&(_, id, _)) = staged.iter().find(|(s, _, _)| *s == source) {
        return Ok(id);
    }
    let kind = match source {
        patch_scripts::SharedSource::Transport(src) => {
            transport_clock(&snapshot.document().data().transport, src)?
        }
        patch_scripts::SharedSource::Controller(kind) => IrNodeKind::Controller { kind },
        patch_scripts::SharedSource::Note(_) => {
            return Err(ModGridRefusal::ScriptInput("note input".into()).into());
        }
    };
    let id = take_address(next, "mod grid script shared source")?;
    staged.push((source, id, kind));
    Ok(id)
}

/// Bind one prepared Control YAMS script in a Mod Grid run.
///
/// Global-scope scripts use `CanonicalScriptIdentity`; every Track-scope run uses
/// `ScriptIdentity::new_canonical_instance_with_history` keyed by `track.as_u64()`, preserving
/// layout-independent seeds and canonical parameter-reservation enforcement on every track without
/// colliding on `LogicalNodeIdentity`.
///
/// Returns `Ok(None)` when a consumed input cable comes from an upstream module that failed or was
/// skipped, so downstream scripts are cleanly omitted instead of silently substituting `0.0`.
pub(super) fn bind_hosted_script(
    ctx: &ScriptEmitContext<'_>,
    staged: PreparedModScript<'_>,
    core_id: CoreNode,
    next: &mut u32,
    shared: &GlobalShared,
    bad_cable_reports: &mut Vec<(NodeId, LowerError)>,
) -> Lowered<Option<CompiledModScript>> {
    let PreparedModScript {
        node,
        def,
        prepared,
        ..
    } = staged;
    let data = ctx.snapshot.document().data();
    let history = patch_scripts::parameter_history(node.id, def)?;
    let state_id = ScriptStateId::new(def.state().as_u64());
    let logical = checked(LogicalNodeIdentity::new(
        namespace(ctx.snapshot),
        node.id.as_u64(),
    ))?;
    let canonical = CanonicalScriptIdentity::new(logical, state_id)
        .map_err(|_| unsupported(node.id, "script canonical identity"))?;
    let mut identity = match ctx.assigned_track {
        None => ScriptIdentity::new_canonical_with_history(core_id, canonical, data.seed, history),
        Some(track) => ScriptIdentity::new_canonical_instance_with_history(
            core_id,
            canonical,
            track.as_u64(),
            data.seed,
            history,
        ),
    };

    let mut reads_only_prepass = true;
    let mut bindings = Vec::new();
    let mut incoming = Vec::new();
    let mut new_shared = Vec::new();

    for input in prepared.inputs() {
        let source = match input {
            SourceInput::LocalParam(_) => continue,
            SourceInput::Context(symbols::Context::Playing) => {
                ScriptSource::Constant(if ctx.is_song {
                    ParameterValue::ONE
                } else {
                    ParameterValue::ZERO
                })
            }
            SourceInput::Macro(_) | SourceInput::Context(_) => {
                let Some(shared_src) = patch_scripts::SharedSource::of_input(input) else {
                    continue;
                };
                reads_only_prepass &= shared_src.runs_ahead();
                let src_core =
                    shared_node(shared_src, ctx.snapshot, next, shared, &mut new_shared)?;
                ScriptSource::Signal {
                    node: src_core,
                    port: PortId::FIRST,
                }
            }
            SourceInput::ControlIn(index) => {
                let port_name = CONTROL_IN_PORTS
                    .get(usize::from(*index))
                    .ok_or_else(|| unsupported(node.id, "script control input"))?;
                let edge = ctx
                    .candidate
                    .edges
                    .iter()
                    .find(|e| e.to.node == node.id && e.to.port.as_str() == *port_name);
                match edge {
                    None => ScriptSource::Constant(ParameterValue::ZERO),
                    Some(edge) => {
                        let src_node = endpoint(ctx.candidate, edge.from.node)?;
                        let Some(src_local) = ctx.local_nodes.iter().find(|n| n.id == src_node.id)
                        else {
                            // Upstream module failed or was skipped: omit this dependent script so
                            // expressions like `1 - in1` never emit unintended modulation.
                            return Ok(None);
                        };
                        match outlet(src_node, &edge.from.port) {
                            Ok((src_port, SignalDomain::Control)) => {
                                reads_only_prepass &= src_local.runs_ahead;
                                if !incoming.contains(&src_node.id) {
                                    incoming.push(src_node.id);
                                }
                                ScriptSource::Signal {
                                    node: src_local.core,
                                    port: src_port,
                                }
                            }
                            Ok((_, _)) => {
                                bad_cable_reports.push((
                                    node.id,
                                    ModGridRefusal::Input(edge.to.port.clone()).into(),
                                ));
                                ScriptSource::Constant(ParameterValue::ZERO)
                            }
                            Err(err) => {
                                bad_cable_reports.push((src_node.id, err));
                                ScriptSource::Constant(ParameterValue::ZERO)
                            }
                        }
                    }
                }
            }
            _ => {
                let reason = unsupported_script_input(input).unwrap_or("unsupported input");
                return Err(ModGridRefusal::ScriptInput(reason.into()).into());
            }
        };
        bindings.push(ScriptBinding {
            input: input.clone(),
            source,
        });
    }

    let program = prepared
        .bind(&mut identity, &bindings)
        .map_err(|diagnostics| Fault::ScriptCompilation {
            script: node.id,
            diagnostics,
        })?;
    let program = patch_scripts::apply_initial_values(node.id, def, program)?;
    Ok(Some(CompiledModScript {
        program,
        runs_ahead: reads_only_prepass,
        incoming,
        new_shared,
    }))
}
