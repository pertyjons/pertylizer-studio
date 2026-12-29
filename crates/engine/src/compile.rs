//! Admission: compiling a plan against one profile.
//!
//! Admission happens **off the audio thread, once per prepared plan**, and it has
//! exactly two outcomes: a prepared plan, or a refusal with an attributable
//! diagnostic. It never truncates, clamps, or drops to make a plan fit — exceeding a
//! limit may not rewrite authored data — and it returns a resource report either
//! way, because a refusal is a report plus an error and never an error alone.

mod compilation_storage;
mod input_work;
mod lookup;
mod lowering_schedule;
#[cfg(test)]
mod lowering_schedule_original;
mod modulation_work;
use lowering_schedule::Lowering;
#[cfg(test)]
mod lookup_original;
mod lowering_tables;
#[cfg(test)]
mod lowering_tables_original;
mod note_binding;
#[cfg(test)]
mod note_binding_original;
mod post_lowering;
#[cfg(test)]
mod post_lowering_original;
#[cfg(test)]
pub(crate) mod post_lowering_tests;
mod routing;
#[cfg(test)]
mod routing_original;
mod sample_selection;
mod warning_storage;
#[cfg(test)]
mod warning_storage_original;
use warning_storage::Collector as _;
#[cfg(test)]
mod step_input_tests;
pub mod storage;
#[cfg(test)]
use std::collections::HashMap;

use crate::arena::{self, ArenaPolicy};
use crate::diagnostics::{CompileError, CompileWarning};
use crate::ir::{GraphIr, IrNodeKind, IrObject, NodeId, PlanDeclarations, PortId};
use crate::node::kernels::{MAX_INPUTS, PreparedNode};
use crate::node::{self, NodeDescriptor, NoteMagnitude};
use crate::plan::{
    BufferSlot, CompiledPlan, NodeRole, NodeSlot, NodeStep, NoteAddress, NoteMagnitudeTarget,
    NoteSlot, NoteTarget, ParameterAddress, ParameterSlot, ParameterTarget, PlanOp,
    VoiceInstanceIndex, issue_plan_id,
};
use crate::profile::HostProfile;
use crate::quantities::{
    ChannelLayout, EdgeCount, EventCount, HeldNoteCount, InstructionCount, NodeCount,
    PreparedBytes, RecordCount, SlotCount, TapCount,
};
use crate::report::{
    Fit, ReportedQuantities, ResourceAmount, ResourceField, ResourceReport, ResourceRow,
};
use crate::time::{FrameCount, QUANTUM_FRAMES};
use crate::validate::{Validated, validate};

#[cfg(test)]
mod plan_identity_exhaustion;

/// The preparation input.
///
/// It carries the profile and nothing the profile already owns. The master plan's
/// sketch also held a `sample_rate`, which the `Current` specification puts in
/// `HostCapabilities`; carrying both would give one stream two rates, and the plan is
/// updated in the same change that removed it — the same footing as ADR-0001's
/// removal of `quantum` from this struct.
#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct RenderConfig {
    host_profile: HostProfile,
}

impl RenderConfig {
    /// A configuration over one profile.
    pub const fn new(host_profile: HostProfile) -> Self {
        Self { host_profile }
    }

    /// The profile a plan is admitted against.
    pub const fn host_profile(&self) -> &HostProfile {
        &self.host_profile
    }
}

/// Everything compilation has to say.
///
/// The report is present whether or not a plan came out, which is `HOST-INV-006`.
#[derive(Debug, PartialEq)]
#[must_use]
pub struct CompileOutcome {
    report: ResourceReport,
    warnings: warning_storage::Warnings,
    plan: Result<CompiledPlan, CompileError>,
}

impl CompileOutcome {
    fn new(
        report: ResourceReport,
        warnings: warning_storage::Warnings,
        plan: Result<CompiledPlan, CompileError>,
    ) -> Self {
        let plan = match (plan, warnings.failure()) {
            (Ok(prepared), Some(cause)) => {
                drop(prepared);
                Err(cause.into())
            }
            (plan, _) => plan,
        };
        Self {
            report,
            warnings,
            plan,
        }
    }
    /// What the plan asked for and what was available.
    pub const fn report(&self) -> &ResourceReport {
        &self.report
    }

    /// Findings. A refused outcome can mark warning details as incomplete.
    pub fn warnings(&self) -> &[CompileWarning] {
        self.warnings.as_slice()
    }

    /// The prepared plan, or why there is none.
    pub const fn plan(&self) -> Result<&CompiledPlan, &CompileError> {
        match &self.plan {
            Ok(plan) => Ok(plan),
            Err(error) => Err(error),
        }
    }

    /// Take the prepared plan, dropping the report and warning findings.
    pub fn into_plan(self) -> Result<CompiledPlan, CompileError> {
        self.plan
    }
}

/// Compile `ir` against `config`.
///
/// The order is deliberate, and P02-T004 changed it. It is, exactly:
///
/// 1. build a **preflight** report over an arena size that can be known without an
///    assignment — one buffer per signal, an upper bound, and the report says so;
/// 2. **validate the structure**, because an invalid cable is the actionable diagnostic
///    and refusing a malformed graph on a limit instead would hide it;
/// 3. refuse on any admission-checked field **before** the arena row, so a graph the
///    profile refuses outright never reaches lowering or liveness analysis;
/// 4. lower, assign the arena, and rebuild the report over what it actually takes;
/// 5. refuse on any remaining field.
///
/// Field order decides which refusal a plan gets, so step 3 stops at the arena row: a
/// later field must not be reported ahead of a scratch overrun the exact figure would
/// have found. Structure moved ahead of the limits because the arena's size is a
/// function of the assignment — reuse means a plan allocates fewer buffers than it has
/// signals — and a report built before lowering can only state an upper bound, which
/// refuses plans that fit. Every refusal still carries a report, which `HOST-INV-006`
/// admits no exception to; a refusal from step 2 or 3 carries the preflight one, marked
/// as estimated.
pub fn compile(ir: &GraphIr, config: &RenderConfig) -> CompileOutcome {
    compile_with(ir, config, ArenaPolicy::Reuse)
}

/// Compile under a chosen arena policy.
///
/// Crate-private, and [`ArenaPolicy::NoReuse`] exists for ADR-0005 clause 8's
/// behavioural check alone: the same plan compiled both ways must render bit-identical
/// audio. It is not reachable from a host profile and is not a supported configuration.
pub(crate) fn compile_with(
    ir: &GraphIr,
    config: &RenderConfig,
    policy: ArenaPolicy,
) -> CompileOutcome {
    compile_with_issuer(ir, config, policy, issue_plan_id)
}

fn compile_with_issuer(
    ir: &GraphIr,
    config: &RenderConfig,
    policy: ArenaPolicy,
    issue: impl FnOnce() -> Option<crate::plan::PlanId>,
) -> CompileOutcome {
    compile_with_sampler_bank(ir, config, policy, issue, &mut NativeSamplerBankReservation)
}

// Private cold-path strategy: failure controls share production admission and lowering.
trait SamplerBankReservation {
    fn reserve(
        &mut self,
        maps: &mut Vec<crate::sample::prepared::PreparedSamplerMap>,
        count: usize,
    ) -> Result<(), std::collections::TryReserveError>;
}
struct NativeSamplerBankReservation;
impl SamplerBankReservation for NativeSamplerBankReservation {
    fn reserve(
        &mut self,
        maps: &mut Vec<crate::sample::prepared::PreparedSamplerMap>,
        count: usize,
    ) -> Result<(), std::collections::TryReserveError> {
        maps.try_reserve_exact(count)
    }
}

fn compile_with_sampler_bank(
    ir: &GraphIr,
    config: &RenderConfig,
    policy: ArenaPolicy,
    issue: impl FnOnce() -> Option<crate::plan::PlanId>,
    reservation: &mut impl SamplerBankReservation,
) -> CompileOutcome {
    compile_with_preparation(
        ir,
        config,
        policy,
        issue,
        reservation,
        &mut crate::sample::preparation::NativeSamplerPreparation,
    )
}

fn compile_with_preparation(
    ir: &GraphIr,
    config: &RenderConfig,
    policy: ArenaPolicy,
    issue: impl FnOnce() -> Option<crate::plan::PlanId>,
    reservation: &mut impl SamplerBankReservation,
    sampler_preparation: &mut dyn crate::sample::preparation::SamplerPreparation,
) -> CompileOutcome {
    let profile = config.host_profile();
    let mut warnings = warning_storage::Warnings::new(ir);
    for program in ir.scripts() {
        if let Some(scope) = ir.scope_of(program.node())
            && let Some(estimate) = program.audio_cost(scope, profile, ir.scope_rate(scope))
            && estimate.per_quantum > estimate.warning_threshold
        {
            warnings.record_warning(CompileWarning::AudioScriptWork { estimate });
        }
    }

    // The initial estimate is available before structural validation or path analysis.
    // Those refusal branches scan its advisory rows before returning it.
    let mut preflight = build_report(
        ir,
        profile,
        arena_upper_bound(ir, profile),
        inserted_records_upper_bound(ir, profile),
        ir.tuning_bytes()
            .saturating_add(ir.sample_bytes())
            .saturating_add(ir.sampler_map_bytes().get())
            .saturating_add(ir.script_bytes()),
        None,
        0,
    )
    .with_estimated_arena();

    // **Structure first**, whatever else is wrong: an invalid cable is the actionable
    // diagnostic, and refusing a malformed graph on a limit instead would hide it. The
    // walk is proportional to a graph the caller has already built, and it is the cheap
    // half — lowering and liveness analysis are what the preflight below protects.
    let validated = match validate(ir, profile.capabilities().channel_layout()) {
        Ok(validated) => validated,
        Err(error) => {
            first_refusal(&preflight, &mut warnings, RefuseUpTo::Arena);
            return CompileOutcome::new(preflight, warnings, Err(error));
        }
    };

    if let Err(error) = ir
        .validate_unison()
        .and_then(|()| crate::oversampling::validate(ir, profile.capabilities().sample_rate()))
    {
        first_refusal(&preflight, &mut warnings, RefuseUpTo::Arena);
        return CompileOutcome::new(preflight, warnings, Err(error));
    }

    let forbidden = ir
        .modulations()
        .iter()
        .map(|edge| edge.target())
        .chain(
            ir.declarations()
                .runtime_parameters
                .iter()
                .flat_map(|program| program.entries().iter())
                .map(|entry| (entry.node(), entry.parameter())),
        )
        .find(|(node, parameter)| {
            *parameter == crate::ir::parameters::SAMPLER_TRIGGER
                && ir.sampler_requires_context(*node)
        });
    if let Some((node, _)) = forbidden {
        first_refusal(&preflight, &mut warnings, RefuseUpTo::Arena);
        return CompileOutcome::new(
            preflight,
            warnings,
            Err(CompileError::SamplerSelection {
                node,
                message: "FirstMatch trigger cannot be modulated or driven by an authored parameter source",
            }),
        );
    }
    let paths = match crate::latency::analyze(
        ir,
        validated.order(),
        profile.capabilities().sample_rate(),
        ir.declarations().compensation,
    ) {
        Ok(paths) => paths,
        Err(error) => {
            first_refusal(&preflight, &mut warnings, RefuseUpTo::Arena);
            return CompileOutcome::new(preflight, warnings, Err(error));
        }
    };
    let report_paths = match paths.try_copy_for_report() {
        Ok(copy) => copy,
        Err(error) => {
            first_refusal(&preflight, &mut warnings, RefuseUpTo::Arena);
            return CompileOutcome::new(preflight, warnings, Err(error.into()));
        }
    };
    // Rebuild the preflight with the analysis's inserted records and history. These
    // rows precede the arena, so omitting compensation can choose the wrong first
    // refusal (mutable state instead of an earlier immutable-data overrun).
    let inserted = u64::from(paths.compensation_records().get());
    preflight = build_report(
        ir,
        profile,
        arena_upper_bound(ir, profile).saturating_add(
            inserted
                .saturating_mul(profile.capabilities().channel_layout().channels() as u64)
                .saturating_mul(u64::from(QUANTUM_FRAMES)),
        ),
        inserted_records_upper_bound(ir, profile).saturating_add(inserted),
        ir.tuning_bytes()
            .saturating_add(ir.sample_bytes())
            .saturating_add(ir.sampler_map_bytes().get())
            .saturating_add(ir.script_bytes()),
        Some(report_paths),
        paths.compensation_history().get(),
    )
    .with_estimated_arena();

    // Then the limits that do not depend on the arena, so an oversized graph is refused
    // before anything is lowered. Only fields *before* the arena row can be decided
    // here: a later field must not be reported ahead of a scratch overrun the exact
    // figure would have found, because a plan over two limits is refused on the first.
    if let Some(error) = first_refusal(&preflight, &mut warnings, RefuseUpTo::Arena) {
        return CompileOutcome::new(preflight, warnings, Err(error));
    }

    // Earlier validation/path/preflight errors retain priority. Do not issue identity or
    // prepare nodes to discover later faults once diagnostic backing is unavailable.
    if let Some(cause) = warnings.failure() {
        return CompileOutcome::new(preflight, warnings, Err(cause.into()));
    }

    let grouped = !ir.declarations().voice_groups.is_empty()
        || !ir.declarations().voice_group_grants.is_empty();
    // Whole-project Native playback has one explicit compiled source. Its
    // admission, identity policy and session copies carry the complete group
    // fees. Other source populations remain unavailable until qualified.
    let exclusive_compiled = matches!(
        ir.declarations().note_producers.as_slice(),
        [producer] if producer.compiled
    );
    if grouped && !exclusive_compiled {
        warnings.extend_from_slice(validated.warnings());
        return CompileOutcome::new(
            preflight,
            warnings,
            Err(CompileError::VoiceGroupExecutionUnavailable),
        );
    }

    let mut sampler_maps = Vec::new();
    let sampler_count = ir
        .nodes()
        .iter()
        .filter(|node| {
            matches!(
                node.kind(),
                IrNodeKind::Sampler { .. } | IrNodeKind::NoteSampler { .. }
            )
        })
        .count();
    if let Some(node) = ir.nodes().iter().find(|node| {
        matches!(
            node.kind(),
            IrNodeKind::Sampler { .. } | IrNodeKind::NoteSampler { .. }
        )
    }) {
        let failure = if reservation
            .reserve(&mut sampler_maps, sampler_count)
            .is_err()
        {
            Some("map-bank allocation failed")
        } else if sampler_maps.capacity() != sampler_count {
            Some("map-bank reservation exceeds preflight layout")
        } else {
            None
        };
        if let Some(message) = failure {
            warnings.extend_from_slice(validated.warnings());
            return CompileOutcome::new(
                preflight,
                warnings,
                Err(CompileError::SamplerSelection {
                    node: node.id(),
                    message,
                }),
            );
        }
    }
    let Some(plan_id) = issue() else {
        warnings.extend_from_slice(validated.warnings());
        return CompileOutcome::new(
            preflight,
            warnings,
            Err(CompileError::PlanIdentityExhausted),
        );
    };
    // Resource rows are recomputed after lowering; the static program workload is unchanged.
    warnings.retain(|warning| matches!(warning, CompileWarning::AudioScriptWork { .. }));
    warnings.extend_from_slice(validated.warnings());
    let lowered = match lower(
        ir,
        profile,
        &validated,
        &mut warnings,
        policy,
        &paths,
        PlanPreparation {
            id: plan_id,
            sampler_maps,
            sampler_preparation,
        },
    ) {
        Ok(lowered) => lowered,
        Err(error) => {
            // No exact arena/report exists. Rebuild findings for the returned preflight,
            // dropping conversions from the incomplete lowering.
            warnings.retain(|warning| matches!(warning, CompileWarning::AudioScriptWork { .. }));
            warnings.extend_from_slice(validated.warnings());
            let refusal =
                first_refusal(&preflight, &mut warnings, RefuseUpTo::Arena).unwrap_or(error.into());
            return CompileOutcome::new(preflight, warnings, Err(refusal));
        }
    };
    let report_paths = match paths.try_copy_for_report() {
        Ok(copy) => copy,
        Err(error) => {
            warnings.retain(|warning| matches!(warning, CompileWarning::AudioScriptWork { .. }));
            warnings.extend_from_slice(validated.warnings());
            first_refusal(&preflight, &mut warnings, RefuseUpTo::Arena);
            return CompileOutcome::new(
                preflight,
                warnings,
                Err(lowered.fault.unwrap_or_else(|| error.into())),
            );
        }
    };
    let report = build_report(
        ir,
        profile,
        lowered.arena_samples() as u64,
        lowered.inserted as u64,
        ir.tuning_bytes()
            .saturating_add(ir.sample_bytes())
            .saturating_add(ir.sampler_map_bytes().get())
            .saturating_add(ir.script_bytes()),
        Some(report_paths),
        lowered.compensation_history,
    );

    // The field scan runs **whatever else is wrong**, because it is also what collects
    // the advisory warnings, and a report whose warnings describe a different plan than
    // its rows is the one thing this contract cannot produce. Which refusal is *returned*
    // is the separate question: a node the stream cannot carry wins, because it is the
    // actionable diagnostic in the same way an invalid cable is — reporting a resource
    // field instead would send a reader to the profile for a plan whose corner frequency
    // is simply above its rate.
    let over_limit = first_refusal(&report, &mut warnings, RefuseUpTo::EveryField);
    let refusal = lowered.fault.or(over_limit);

    let plan = match refusal {
        Some(error) => Err(error),
        None => post_lowering::prepare(lowered, ir, profile, paths, &mut warnings),
    };

    CompileOutcome::new(report, warnings, plan)
}

/// How far through the field order a pass may refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RefuseUpTo {
    /// Only the fields before the arena's, whose exact size needs an assignment.
    Arena,
    /// Every field.
    EveryField,
}

/// The first field the plan exceeds, in field order, collecting advisory warnings.
///
/// Field order, not check order: a plan over two limits is refused on the first rather
/// than on whichever check happened to run first. Warnings are collected over **every**
/// field regardless of how far refusal may reach, so a report and its warnings always
/// describe the same plan.
fn first_refusal(
    report: &ResourceReport,
    warnings: &mut impl warning_storage::Collector,
    scope: RefuseUpTo,
) -> Option<CompileError> {
    let mut refusal = None;
    let mut reached_arena = false;
    for field in ResourceField::ALL {
        if field == ResourceField::BufferScratchBytes {
            reached_arena = true;
        }
        let may_refuse = scope == RefuseUpTo::EveryField || !reached_arena;
        let Some(row) = report.row(field) else {
            continue;
        };
        match row.fit() {
            Fit::Within => {}
            Fit::NotConfigured if field.is_capture_configuration() => {}
            Fit::NotConfigured | Fit::UnitMismatch => {
                if may_refuse {
                    refusal = refusal.or(Some(CompileError::ReportUnitMismatch { field }));
                }
            }
            Fit::Exceeds => {
                if field.is_advisory() {
                    warnings.record_warning(CompileWarning::AdvisoryBudgetExceeded {
                        field,
                        predicted: row.requested(),
                        permitted: row.available(),
                        contributor: row.contributor(),
                    });
                } else if field.is_admission_checked() && may_refuse {
                    refusal = refusal.or(Some(CompileError::LimitExceeded {
                        field,
                        requested: row.requested(),
                        available: row.available(),
                        responsible: row.contributor(),
                    }));
                }
            }
        }
    }
    refusal
}

/// The report, over an arena size and a record count the caller has established.
fn build_report(
    ir: &GraphIr,
    profile: &HostProfile,
    arena_samples: u64,
    inserted_records: u64,
    tuning_bytes: u64,
    paths: Option<crate::latency::PathLatencies>,
    compensation_history: u64,
) -> ResourceReport {
    let (script_work, script_contributor) = ir.script_instructions_per_quantum();
    ResourceReport::compiler(
        build_rows(
            ir,
            profile,
            arena_samples,
            inserted_records,
            tuning_bytes.saturating_add(
                paths
                    .as_ref()
                    .map_or(0, crate::latency::PathLatencies::prepared_bytes),
            ),
            compensation_history,
            paths.as_ref(),
        ),
        paths,
        ReportedQuantities::new(
            script_work,
            script_contributor,
            ir.declared_tail(profile.capabilities().sample_rate()),
        ),
        profile.capabilities().source(),
    )
}

/// How many **samples** the arena will hold at most, for a report built before lowering.
///
/// The only caller is the preflight report — a plan refused on structure or on an earlier
/// field never reaches an assignment, and still owes a scratch row. Once lowering has run,
/// the exact figure is the assignment's own extent and this bound is not consulted.
///
/// Samples rather than buffers since ADR-0041 clause 2: `Q` per producing node, plus
/// `c * Q` for the widening a mono signal reaching a wider output needs — one operation,
/// not one per channel, which is clause 8. Two earlier revisions of this bound were wrong
/// in the same direction: one counted only the producing nodes, so a stereo plan was
/// admitted against a budget it then allocated past, and one kept counting buffers after
/// the report started reading samples, which understated a refused plan's scratch row by
/// a factor of the quantum.
fn arena_upper_bound(ir: &GraphIr, profile: &HostProfile) -> u64 {
    let maximum = ir
        .tunings()
        .iter()
        .map(|t| ir.scope_rate(t.scope()).multiplier())
        .max()
        .unwrap_or(1);
    let quantum = u64::from(QUANTUM_FRAMES) * u64::from(maximum);
    let channels = profile.capabilities().channel_layout().channels() as u64;
    // One region per **scheduled** authored record: a voice-scope node is scheduled once per
    // instance (`P06-S001`) and every instance writes its own `Q`, so the bound counts the
    // instances, not the nodes — an independent review found it counting each authored
    // node once and understating a four-voice plan's exact arena.
    let producers = ir
        .nodes()
        .iter()
        .fold(u64::from(ir.state_records(0).get()), |total, n| {
            total.saturating_add(
                (ir.output_count(n.id()).saturating_sub(1) as u64)
                    .saturating_mul(u64::from(ir.scope_voice_instances(n.scope()).get())),
            )
        });
    // **Samples**, not buffers, since ADR-0041 clause 2: an authored node writes `Q` and
    // the widening writes `c * Q`, so a count of regions no longer describes an amount of
    // memory. Reporting one where the other is expected is what makes a refused plan's
    // scratch row wrong by a factor of the quantum.
    producers.saturating_mul(quantum).saturating_add(
        inserted_records_upper_bound(ir, profile)
            .saturating_mul(channels)
            .saturating_mul(quantum),
    )
}

/// How many operations the **compiler** adds beyond the authored nodes, at most.
///
/// **One**, where a mono signal is widened at the output — ADR-0041 clause 8 makes the
/// widening a single operation writing one `c * Q` region, where ADR-0002 clause 7 gave
/// each further channel its own. It is both a buffer and a prepared record, so it costs
/// what an operation costs. Only an output something reaches is widened: lowering skips
/// one with no incoming edge, so charging it would refuse a plan that fits. An unreached
/// output is admitted with a warning rather than refused, which is exactly the case that
/// would otherwise be measured against memory it never takes.
fn inserted_records_upper_bound(ir: &GraphIr, profile: &HostProfile) -> u64 {
    ir.inserted_records(profile.capabilities().channel_layout())
}

/// The mix channels a plan compiles: its `Channel` nodes in a channel scope
/// (`SOUND-INV-031`); a strip in a bus scope is a bus's (`SOUND-INV-034`).
pub(crate) fn compiled_channels(ir: &GraphIr) -> crate::quantities::MixChannelCount {
    let count = ir
        .nodes()
        .iter()
        .filter(|node| {
            matches!(node.kind(), IrNodeKind::Channel { .. })
                && matches!(node.scope(), crate::ir::ExecutionScope::Channel(_))
        })
        .count();
    crate::quantities::MixChannelCount::measured(u32::try_from(count).unwrap_or(u32::MAX))
}

/// The buses a plan compiles: its `Channel` nodes in a bus scope (`SOUND-INV-034`).
pub(crate) fn compiled_buses(ir: &GraphIr) -> crate::quantities::BusCount {
    let count = ir
        .nodes()
        .iter()
        .filter(|node| {
            matches!(node.kind(), IrNodeKind::Channel { .. })
                && matches!(node.scope(), crate::ir::ExecutionScope::Bus(_))
        })
        .count();
    crate::quantities::BusCount::measured(u32::try_from(count).unwrap_or(u32::MAX))
}

/// The most sends any one channel or bus of the plan has (`SOUND-INV-034`): the send nodes
/// of each tagged scope, pre-fader and post-fader together, as V1's per-channel list holds
/// both (`LIMIT-0024`).
pub(crate) fn sends_on_the_busiest_channel(ir: &GraphIr) -> crate::quantities::SendCount {
    ir.busiest_send_count()
}

/// The voice-scope nodes whose output is read by a node outside the voice scope, each once,
/// in ascending identity.
pub(crate) fn voice_sum_sources(ir: &GraphIr) -> &[NodeId] {
    ir.voice_sum_sources()
}

/// One row per field that carries an amount, in field order.
/// The amount a declared aggregate requests, named exactly.
///
/// `HOST-INV-006` requires a row to carry the amount a plan **requested**, and a declared
/// aggregate can sum past what an `EventCount` names. Saturating made the report understate
/// the request and, against a profile limit of `u32::MAX`, read `Within` for a total it
/// exceeded. [`ResourceAmount::EventsBeyondCount`] carries the real figure, so the ordinary
/// row comparison refuses the plan and names the field — no separate error, and no arithmetic
/// the reader has to trust.
fn events_requested(total: u64) -> ResourceAmount {
    u32::try_from(total).map_or_else(
        |_| {
            // The `None` arm is unreachable: `try_from` failed, so the value exceeds
            // `u32::MAX`, which is exactly what the constructor validates. Written as a
            // fallback rather than an `expect` because a report row must not panic the
            // compiler, and the saturating value is the closest honest thing left to say.
            crate::report::EventsBeyondCount::new(total).map_or(
                ResourceAmount::Events(EventCount::measured(u32::MAX)),
                ResourceAmount::EventsBeyondCount,
            )
        },
        |fits| ResourceAmount::Events(EventCount::measured(fits)),
    )
}

fn build_rows(
    ir: &GraphIr,
    profile: &HostProfile,
    arena_samples: u64,
    inserted_records: u64,
    tuning_bytes: u64,
    compensation_history: u64,
    paths: Option<&crate::latency::PathLatencies>,
) -> [ResourceRow; ResourceField::COUNT] {
    let capabilities = profile.capabilities();
    let limits = profile.limits();
    let declarations = ir.declarations();

    let (node_prepared_bytes, node_contributor) = ir.prepared_bytes(inserted_records);
    // `SOUND-INV-021`'s prepared tunings are immutable plan data like a node's prepared
    // record, so they are charged to the same row. The contributor stays the node that set
    // the record width unless the tables outweigh every node's records, in which case no
    // single authored object is responsible and the plan is — which is what `IrObject::Plan`
    // means in this report.
    let program_bytes = crate::producer_programs::declaration_bytes(declarations);
    let prepared_bytes = PreparedBytes::measured(
        node_prepared_bytes
            .get()
            .saturating_add(tuning_bytes)
            .saturating_add(program_bytes),
    );
    let prepared_contributor =
        if tuning_bytes.saturating_add(program_bytes) > node_prepared_bytes.get() {
            IrObject::Plan
        } else {
            node_contributor
        };
    let (mutable_bytes, mutable_contributor) =
        ir.mutable_bytes(inserted_records, capabilities.sample_rate());
    let mutable_bytes =
        PreparedBytes::measured(mutable_bytes.get().saturating_add(compensation_history));
    let (peak_fan_out, fan_out_contributor) = ir.peak_fan_out();
    // The same count the prepared and mutable rows are over: a node with a kernel, plus
    // whatever the compiler inserted. The renderer allocates one state — and one control
    // range — per one of these, so a second formula here could disagree with preparation.
    let declared_note_ranges = declarations
        .note_producers
        .iter()
        .map(|producer| producer.simultaneous_notes);
    let scratch_bytes = scratch_bytes(
        profile,
        arena_samples,
        ir.state_records(inserted_records),
        declared_note_ranges,
        ScratchWriteWidths::new(
            crate::render::release_group_writes(ir.max_writes_per_note())
                .fanned_out(ir.sample_positioned_fan_out())
                .widest(ir.steal_expansion_with_paths(paths)),
            ir.max_writes_per_note(),
        ),
        ir.modulated_sample_positioned_rows(),
        ir.voice_instances(),
    );

    let internal_bound = declarations
        .internal_producers
        .iter()
        .fold(0_u32, |count, producer| {
            count.saturating_add(producer.per_quantum().get())
        });
    let scratch_bytes = PreparedBytes::measured(scratch_bytes.get().saturating_add(
        crate::producer_programs::internal_scratch_bytes(EventCount::measured(internal_bound)),
    ));
    let scratch_bytes = PreparedBytes::measured(
        scratch_bytes.get().saturating_add(
            (declarations.runtime_parameters.len() as u64)
                .saturating_mul(size_of::<EventCount>() as u64),
        ),
    );
    let node_count = NodeCount::measured(u32::try_from(ir.nodes().len()).unwrap_or(u32::MAX));
    // A modulation edge is an edge of the plan (`SOUND-INV-027`): it is walked by the
    // schedule and read every quantum, so it is admitted against the same count.
    let edge_count = EdgeCount::measured(
        u32::try_from(ir.edges().len().saturating_add(ir.modulations().len())).unwrap_or(u32::MAX),
    );
    // `SOUND-INV-022`: the taps a plan carries are its nodes' declarations', and nothing
    // else's — the same walk the lowering makes, so the admitted count is the table's.
    // One row per instance of a voice-scope node (`P06-S001`): a monitor in the voice scope
    // is one signal point per voice, and each is admitted.
    let tap_count = TapCount::measured(
        u32::try_from(ir.nodes().iter().fold(0_usize, |total, node| {
            let per_instance =
                crate::node::declaration(node.kind()).map_or(0, |declared| declared.taps.len());
            let instances =
                usize::try_from(ir.scope_voice_instances(node.scope()).get()).unwrap_or(usize::MAX);
            total.saturating_add(per_instance.saturating_mul(instances))
        }))
        .unwrap_or(u32::MAX),
    );

    // Capability rows report what the stream was prepared against. A capability is
    // not a budget a plan spends, so requested and available are the same queried
    // value; the row exists because `HOST-INV-006` covers every field, and because a
    // reader of a refusal needs to see what the plan was measured against.
    let row_sample_rate = ResourceRow::new(
        ResourceField::SampleRate,
        ResourceAmount::Rate(capabilities.sample_rate()),
        ResourceAmount::Rate(capabilities.sample_rate()),
        IrObject::Plan,
    );
    let row_maximum_block_size = ResourceRow::new(
        ResourceField::MaximumBlockSize,
        ResourceAmount::Frames(capabilities.maximum_block_size()),
        ResourceAmount::Frames(capabilities.maximum_block_size()),
        IrObject::Plan,
    );
    // Phase 1's only output operation writes whatever layout the stream has, so this
    // row reports and cannot fail. A plan that declares a layout of its own — and
    // the mismatch that becomes possible with it — arrives with ADR-0002.
    let row_channel_layout = ResourceRow::new(
        ResourceField::ChannelLayout,
        ResourceAmount::Layout(capabilities.channel_layout()),
        ResourceAmount::Layout(capabilities.channel_layout()),
        output_object(ir),
    );
    // The informative form of the rate limit: the prepared rate against the range.
    // Construction already refused a rate outside it, so this row can only report —
    // which is `HOST-INV-007`'s narrowing, made visible in the report.
    let row_accepted_sample_rates = ResourceRow::new(
        ResourceField::AcceptedSampleRates,
        ResourceAmount::Rate(capabilities.sample_rate()),
        ResourceAmount::RateRange(limits.stream().accepted_sample_rates()),
        IrObject::Plan,
    );

    let row_max_nodes = ResourceRow::new(
        ResourceField::MaxNodes,
        ResourceAmount::Nodes(node_count),
        ResourceAmount::Nodes(limits.graph().max_nodes()),
        IrObject::Plan,
    );
    let row_max_edges = ResourceRow::new(
        ResourceField::MaxEdges,
        ResourceAmount::Edges(edge_count),
        ResourceAmount::Edges(limits.graph().max_edges()),
        IrObject::Plan,
    );
    let row_max_fan_out_per_port = ResourceRow::new(
        ResourceField::MaxFanOutPerPort,
        ResourceAmount::FanOut(peak_fan_out),
        ResourceAmount::FanOut(limits.graph().max_fan_out_per_port()),
        fan_out_contributor,
    );
    let row_max_mod_graph_nodes = ResourceRow::new(
        ResourceField::MaxModGraphNodes,
        ResourceAmount::Nodes(declarations.mod_graph_nodes),
        ResourceAmount::Nodes(limits.graph().max_mod_graph_nodes()),
        IrObject::Plan,
    );
    let row_max_note_graph_nodes = ResourceRow::new(
        ResourceField::MaxNoteGraphNodes,
        ResourceAmount::Nodes(declarations.note_graph_nodes),
        ResourceAmount::Nodes(limits.graph().max_note_graph_nodes()),
        IrObject::Plan,
    );

    let (requested_voices, voice_contributor) = crate::ir::voice_groups::report(
        ir,
        limits.voices().minimum_voices_per_instrument(),
        limits.voices().maximum_voices_per_instrument(),
    );
    let row_voices_per_instrument = ResourceRow::new(
        ResourceField::VoicesPerInstrument,
        ResourceAmount::Voices(requested_voices),
        ResourceAmount::VoiceRange(
            limits.voices().minimum_voices_per_instrument(),
            limits.voices().maximum_voices_per_instrument(),
        ),
        voice_contributor,
    );
    // `P06-S001`: the voices a plan renders are derived from its producers' identity ranges
    // — one instance per index — and admitted here as that count, not as a declaration that
    // could disagree with what the renderer instantiates. A plan with no voice-scope node
    // instantiates nothing per voice and requests none.
    let voices = if ir.has_voice_scope() {
        ir.voice_instances()
    } else {
        crate::quantities::VoiceCount::NONE
    };
    let row_max_active_voices = ResourceRow::new(
        ResourceField::MaxActiveVoices,
        ResourceAmount::Voices(voices),
        ResourceAmount::Voices(limits.voices().max_active_voices()),
        IrObject::Plan,
    );
    // ADR-0047 clause 3's identity partition covers a **superset** of the hold partition —
    // every note-on needs an occurrence while only some need a hold — so it sums every
    // producer, compiled included. The plan's own `held_notes` is the larger of the two
    // claims it can make about itself, and a producer set that outran it would be a plan
    // disagreeing with itself before any profile was consulted.
    let declared_notes = declarations
        .note_producers
        .iter()
        .fold(0_u64, |total, producer| {
            total.saturating_add(u64::from(producer.simultaneous_notes.get()))
        });
    let held = HeldNoteCount::measured(
        u32::try_from(declared_notes.max(u64::from(declarations.held_notes.get())))
            .unwrap_or(u32::MAX),
    );
    let row_max_held_notes = ResourceRow::new(
        ResourceField::MaxHeldNotes,
        ResourceAmount::HeldNotes(held),
        ResourceAmount::HeldNotes(limits.voices().max_held_notes()),
        IrObject::Plan,
    );
    let row_retirement_crossfade = ResourceRow::new(
        ResourceField::RetirementCrossfade,
        ResourceAmount::Frames(limits.voices().retirement_crossfade()),
        ResourceAmount::Frames(limits.voices().retirement_crossfade()),
        IrObject::Plan,
    );
    // A plan swap retires whatever is sounding, so the request is the plan's own
    // voice count. The budget is derived from `max_active_voices` precisely so this
    // row cannot exceed: a voice cannot be refused retirement.
    let row_max_concurrent_retiring_voices = ResourceRow::new(
        ResourceField::MaxConcurrentRetiringVoices,
        ResourceAmount::Voices(voices),
        ResourceAmount::Voices(limits.voices().max_concurrent_retiring_voices()),
        IrObject::Plan,
    );

    // The cap itself is now reported rather than requested: no plan asks for it directly,
    // and it cannot be exceeded without a share being exceeded first, since the shares sum
    // to at most the cap.
    let row_max_events_per_quantum = ResourceRow::new(
        ResourceField::MaxEventsPerQuantum,
        ResourceAmount::Events(limits.events().max_events_per_quantum()),
        ResourceAmount::Events(limits.events().max_events_per_quantum()),
        IrObject::Plan,
    );
    let row_max_note_expansion_per_tick = ResourceRow::new(
        ResourceField::MaxNoteExpansionPerTick,
        ResourceAmount::Events(declarations.note_expansion_per_tick),
        ResourceAmount::Events(limits.events().max_note_expansion_per_tick()),
        IrObject::Plan,
    );
    // ADR-0046 clause 1's third authored relation: "the plan-wide aggregate maximum of
    // simultaneously retained authored future events fits the headroom above that floor",
    // the floor being `compiled_event_share * max_quanta_per_callback`. The row asks for the
    // **larger** of the plan's own in-flight claim and that floor plus the authored
    // retention, which is the shape [`ResourceField::MaxHeldNotes`] above already uses: two
    // claims a plan makes about one store, and the store must satisfy both. Composing them
    // by addition instead would double-count a plan that already folded its authored sources
    // into its own figure, and refuse a plan that is in fact admissible.
    //
    // The floor is recomputed here rather than read back, because profile construction
    // checks it as a relation and keeps no field for it. A capability that cannot name its
    // own callback extent has already failed construction, so the fallback below is
    // unreachable through a constructed profile; it is a saturating floor rather than an
    // `expect`, because a value this row cannot compute must not panic the compiler.
    let compiled_floor = capabilities
        .max_quanta_per_callback()
        .ok()
        .and_then(|quanta| {
            limits
                .events()
                .shares()
                .compiled_event_share()
                .checked_over(quanta)
        })
        .map_or(0_u64, |floor| u64::from(floor.get()));
    let retained = declarations
        .authored_sources
        .iter()
        .fold(compiled_floor, |total, source| {
            total.saturating_add(u64::from(source.retained_future.get()))
        });
    let in_flight = retained.max(u64::from(declarations.scheduled_events_in_flight.get()));
    let row_max_scheduled_events_in_flight = ResourceRow::new(
        ResourceField::MaxScheduledEventsInFlight,
        events_requested(in_flight),
        ResourceAmount::Events(limits.events().max_scheduled_events_in_flight()),
        IrObject::Plan,
    );
    let row_forward_event_horizon = ResourceRow::new(
        ResourceField::ForwardEventHorizon,
        ResourceAmount::Frames(limits.events().forward_event_horizon()),
        ResourceAmount::Frames(limits.events().forward_event_horizon()),
        IrObject::Plan,
    );
    let row_command_queue_capacity = ResourceRow::new(
        ResourceField::CommandQueueCapacity,
        ResourceAmount::Events(limits.events().queues().command_queue_capacity()),
        ResourceAmount::Events(limits.events().queues().command_queue_capacity()),
        IrObject::Plan,
    );
    let row_event_egress_capacity = ResourceRow::new(
        ResourceField::EventEgressCapacity,
        ResourceAmount::Events(limits.events().queues().event_egress_capacity()),
        ResourceAmount::Events(limits.events().queues().event_egress_capacity()),
        IrObject::Plan,
    );

    let row_max_observation_taps = ResourceRow::new(
        ResourceField::MaxObservationTaps,
        ResourceAmount::Taps(tap_count),
        ResourceAmount::Taps(limits.observation().max_observation_taps()),
        IrObject::Plan,
    );
    let row_telemetry_ring_frames = ResourceRow::new(
        ResourceField::TelemetryRingFrames,
        ResourceAmount::Frames(limits.observation().telemetry_ring_frames()),
        ResourceAmount::Frames(limits.observation().telemetry_ring_frames()),
        IrObject::Plan,
    );
    let row_analyzer_fft_size = ResourceRow::new(
        ResourceField::AnalyzerFftSize,
        ResourceAmount::Frames(limits.observation().analyzer_fft_size()),
        ResourceAmount::Frames(limits.observation().analyzer_fft_size()),
        IrObject::Plan,
    );

    // `SOUND-INV-031`: the channels a plan renders are its `Channel` nodes, counted from the
    // IR rather than taken from a declaration that could disagree with what is compiled.
    let row_max_mix_channels = ResourceRow::new(
        ResourceField::MaxMixChannels,
        ResourceAmount::MixChannels(compiled_channels(ir)),
        ResourceAmount::MixChannels(limits.mixing().max_mix_channels()),
        IrObject::Plan,
    );
    // `SOUND-INV-034`: the buses are the plan's bus strips and a channel's sends are the
    // send nodes of its tagged scope, both counted from the IR as the channels are.
    let row_max_buses = ResourceRow::new(
        ResourceField::MaxBuses,
        ResourceAmount::Buses(compiled_buses(ir)),
        ResourceAmount::Buses(limits.mixing().max_buses()),
        IrObject::Plan,
    );
    let row_max_sends_per_channel = ResourceRow::new(
        ResourceField::MaxSendsPerChannel,
        ResourceAmount::Sends(sends_on_the_busiest_channel(ir)),
        ResourceAmount::Sends(limits.mixing().max_sends_per_channel()),
        ir.busiest_send(),
    );

    let sampler_rows = sampler_selection::rows(ir, profile);
    let row_prepared_immutable_bytes = ResourceRow::new(
        ResourceField::PreparedImmutableBytes,
        ResourceAmount::Bytes(prepared_bytes),
        ResourceAmount::Bytes(limits.memory().prepared_immutable_bytes()),
        prepared_contributor,
    );
    let row_mutable_state_bytes = ResourceRow::new(
        ResourceField::MutableStateBytes,
        ResourceAmount::Bytes(mutable_bytes),
        ResourceAmount::Bytes(limits.memory().mutable_state_bytes()),
        mutable_contributor,
    );
    let row_buffer_scratch_bytes = ResourceRow::new(
        ResourceField::BufferScratchBytes,
        ResourceAmount::Bytes(scratch_bytes),
        ResourceAmount::Bytes(limits.memory().buffer_scratch_bytes()),
        IrObject::Plan,
    );

    let script_rows = script_rows(ir, profile);

    let row_max_held_notes_per_take = ResourceRow::new(
        ResourceField::MaxHeldNotesPerTake,
        ResourceAmount::HeldNotes(declarations.held_notes_per_take),
        ResourceAmount::HeldNotes(limits.recording().max_held_notes_per_take()),
        IrObject::Plan,
    );
    let row_max_recorded_events_per_take = ResourceRow::new(
        ResourceField::MaxRecordedEventsPerTake,
        ResourceAmount::Events(declarations.recorded_events_per_take),
        ResourceAmount::Events(limits.recording().max_recorded_events_per_take()),
        IrObject::Plan,
    );

    let predicted = ir
        .predicted_quantum_cost_ratio(capabilities.sample_rate())
        .unwrap_or(limits.cost().predicted_quantum_cost_ratio());
    let row_predicted_quantum_cost_ratio = ResourceRow::new(
        ResourceField::PredictedQuantumCostRatio,
        ResourceAmount::Ratio(predicted),
        ResourceAmount::Ratio(limits.cost().predicted_quantum_cost_ratio()),
        IrObject::Plan,
    );

    // The declaration is **compiled** work — `PlanDeclarations::events_per_quantum` is
    // statically knowable events, and data-dependent expansion is admitted separately — so
    // it is checked against the compiled producer's share rather than against the cap the
    // six shares partition. Checking it against the cap would admit a plan that exceeds its
    // entitlement and then faults at publication, which ADR-0046 clause 3 forbids: a
    // compiled runtime miss is a producer defect, so an admitted plan must not reach one.
    let row_compiled_event_share = ResourceRow::new(
        ResourceField::CompiledEventShare,
        ResourceAmount::Events(declarations.events_per_quantum),
        ResourceAmount::Events(limits.events().shares().compiled_event_share()),
        IrObject::Plan,
    );

    // ADR-0046's producer partition. Each row reports the profile's own value on both
    // sides, as the other construction-checked capacities do: a plan does not request a
    // share, so there is no requested amount that could differ. What the rows carry is
    // the partition itself, so a report shows which class a later admission refusal was
    // charged against rather than only the cap it summed to.
    // ADR-0046 clause 5's plan-wide authored aggregate, **summed**. The record allows two
    // sources that fit individually to be rejected together "unless the compiler proves them
    // mutually exclusive"; no such proof exists and none is built here, so every declared
    // source counts. Summing is the conservative direction: it can refuse a plan whose
    // sources never actually coincide, never admit one whose sources do.
    let parameter_authored = declarations
        .runtime_parameters
        .iter()
        .fold(0_u64, |sum, program| {
            sum.saturating_add(u64::from(program.destination_occupancy().get()))
        });
    let authored = declarations
        .authored_sources
        .iter()
        .fold(parameter_authored, |total, source| {
            total.saturating_add(u64::from(source.destination_occupancy.get()))
        });
    let row_authored_runtime_event_share = ResourceRow::new(
        ResourceField::AuthoredRuntimeEventShare,
        events_requested(authored),
        ResourceAmount::Events(limits.events().shares().authored_runtime_event_share()),
        IrObject::Plan,
    );
    let row_live_event_share = ResourceRow::new(
        ResourceField::LiveEventShare,
        ResourceAmount::Events(limits.events().shares().live_event_share()),
        ResourceAmount::Events(limits.events().shares().live_event_share()),
        IrObject::Plan,
    );

    // ADR-0051 clause 1's catch-up batch, which `HOST-INV-022` makes the session share's
    // bounded contributor. A locate restores **every** prepared target at once, so the
    // batch's size *is* the plan's addressable-parameter count at every legal locate position
    // — one row per control per node, which is exactly how `parameter_addresses` is lowered
    // below; the per-instance rows behind one address are the renderer's fan-out
    // (`P06-S001`), not rows of the batch. That is why the row has one number to report
    // rather than a worst case to search
    // for, which is what the plan-dependent admission of this share compares. See the note
    // on that row below for the boundary release it is charged alongside.
    // Over the controls that **admit a write**: `SOUND-INV-023`'s not-modulatable control
    // compiles to no target, so the batch has no row for it and the charge must not either.
    let catch_up = ir.nodes().iter().fold(0_u64, |total, node| {
        total.saturating_add(ir.descriptor(node.kind()).map_or(0, |descriptor| {
            descriptor
                .controls
                .iter()
                .filter(|control| control.law.admits_writes())
                .count()
        }) as u64)
    });
    // Plus **one** for ADR-0050 clause 5's boundary mass release, which ADR-0046 clause 6
    // charges to the same share as a single bounded operation rather than as one event per
    // voice. It is published into the same quantum as the batch, so a plan whose catch-up
    // exactly filled the share would overrun at the first seek — and a share overrun is a
    // contract violation that ends the stream, not a load condition it recovers from.
    //
    // Like the compiled row above, this one reports a plan-derived request rather than the
    // profile's value on both sides, **and it is refused**. ADR-0046 clause 1 requires plan
    // admission to check "the maximum destination contribution of one complete eligible
    // session/transport snapshot, including the largest catch-up batch over every legal
    // locate position in that plan", and the paragraph above is why that maximum is one
    // number rather than a search: a locate restores every addressable parameter at once, so
    // the batch's size *is* the address count at every legal position.
    //
    // It did not refuse until this slice. `SessionEventShare` was excluded from
    // `ResourceField::is_admission_checked`, so a plan whose catch-up exceeded the share
    // compiled and faulted at its **first locate** — a share overrun is a contract violation
    // that ends the stream, which is a bad way to learn that a plan was never admissible.
    let session = catch_up.saturating_add(1);
    let row_session_event_share = ResourceRow::new(
        ResourceField::SessionEventShare,
        events_requested(session),
        ResourceAmount::Events(limits.events().shares().session_event_share()),
        IrObject::Plan,
    );

    // ADR-0046 clause 1: "the internal share covers the sum of every **admitted** internal
    // producer's declared per-quantum maximum, which is a complete bound only because clause
    // 2 confines an internal emission to the quantum that generates it". The confinement is
    // why one number per producer suffices; without it a per-quantum rate would say nothing
    // about occupancy at a destination admitted earlier.
    let internal = declarations
        .internal_producers
        .iter()
        .fold(0_u64, |total, producer| {
            total.saturating_add(u64::from(producer.per_quantum().get()))
        });
    let row_internal_event_share = ResourceRow::new(
        ResourceField::InternalEventShare,
        events_requested(internal),
        ResourceAmount::Events(limits.events().shares().internal_event_share()),
        IrObject::Plan,
    );
    let row_release_event_share = ResourceRow::new(
        ResourceField::ReleaseEventShare,
        ResourceAmount::Events(limits.events().shares().release_event_share()),
        ResourceAmount::Events(limits.events().shares().release_event_share()),
        IrObject::Plan,
    );

    // ADR-0046 clause 6's hold partition, summed across the plan's **non-compiled** note-on
    // producers, and emitted here because `ResourceField::ALL` puts it after the release
    // share. Checking one source at a time is not admission: two that each fit can together
    // exceed the capacity, which is the rule the record states for authored envelopes and
    // which holds here for the same reason. A compiled producer contributes nothing — its
    // releases use plan entitlements — and one that declared a hold was already refused.
    let declared_holds = declarations
        .note_producers
        .iter()
        .filter(|producer| !producer.compiled)
        .fold(0_u64, |total, producer| {
            total.saturating_add(u64::from(producer.simultaneous_holds.get()))
        });
    let row_release_hold_capacity = ResourceRow::new(
        ResourceField::ReleaseHoldCapacity,
        ResourceAmount::Events(EventCount::measured(
            u32::try_from(declared_holds).unwrap_or(u32::MAX),
        )),
        ResourceAmount::Events(limits.events().shares().release_hold_capacity()),
        IrObject::Plan,
    );
    let row_performance_ingress_capacity = ResourceRow::new(
        ResourceField::PerformanceIngressCapacity,
        ResourceAmount::Events(limits.events().queues().performance_ingress_capacity()),
        ResourceAmount::Events(limits.events().queues().performance_ingress_capacity()),
        IrObject::Plan,
    );

    // Configuration only: the graph does not reserve capture storage.
    let capture = limits.recording().capture();
    let capture_rows = [
        (
            ResourceField::MaxTrackedInputNotes,
            capture
                .map(|value| ResourceAmount::TrackedInputNotes(value.max_tracked_input_notes()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
        (
            ResourceField::MaxCaptureSources,
            capture
                .map(|value| ResourceAmount::CaptureSources(value.max_capture_sources()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
        (
            ResourceField::MaxCapturePasses,
            capture
                .map(|value| ResourceAmount::CapturePasses(value.max_capture_passes()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
        (
            ResourceField::MaxPendingCaptureResults,
            capture
                .map(|value| ResourceAmount::CaptureResults(value.max_pending_capture_results()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
        (
            ResourceField::MaxCaptureBytes,
            capture
                .map(|value| ResourceAmount::Bytes(value.max_capture_bytes()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
        (
            ResourceField::MaxAudioCaptureFrames,
            capture
                .map(|value| ResourceAmount::Frames(value.max_audio_capture_frames()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
        (
            ResourceField::MaxProjectionTicks,
            capture
                .map(|value| ResourceAmount::ProjectionTicks(value.max_projection_ticks()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
        (
            ResourceField::CaptureLatenessAllowance,
            capture
                .map(|value| ResourceAmount::Frames(value.capture_lateness_allowance()))
                .unwrap_or(ResourceAmount::NotConfigured),
        ),
    ]
    .map(|(field, amount)| ResourceRow::new(field, amount, amount, IrObject::Plan));

    std::array::from_fn(|index| match ResourceField::ALL[index] {
        ResourceField::SampleRate => row_sample_rate,
        ResourceField::MaximumBlockSize => row_maximum_block_size,
        ResourceField::ChannelLayout => row_channel_layout,
        ResourceField::AcceptedSampleRates => row_accepted_sample_rates,
        ResourceField::MaxNodes => row_max_nodes,
        ResourceField::MaxEdges => row_max_edges,
        ResourceField::MaxFanOutPerPort => row_max_fan_out_per_port,
        ResourceField::MaxModGraphNodes => row_max_mod_graph_nodes,
        ResourceField::MaxNoteGraphNodes => row_max_note_graph_nodes,
        ResourceField::VoicesPerInstrument => row_voices_per_instrument,
        ResourceField::MaxActiveVoices => row_max_active_voices,
        ResourceField::MaxHeldNotes => row_max_held_notes,
        ResourceField::RetirementCrossfade => row_retirement_crossfade,
        ResourceField::MaxConcurrentRetiringVoices => row_max_concurrent_retiring_voices,
        ResourceField::MaxEventsPerQuantum => row_max_events_per_quantum,
        ResourceField::MaxNoteExpansionPerTick => row_max_note_expansion_per_tick,
        ResourceField::MaxScheduledEventsInFlight => row_max_scheduled_events_in_flight,
        ResourceField::ForwardEventHorizon => row_forward_event_horizon,
        ResourceField::CommandQueueCapacity => row_command_queue_capacity,
        ResourceField::EventEgressCapacity => row_event_egress_capacity,
        ResourceField::MaxObservationTaps => row_max_observation_taps,
        ResourceField::TelemetryRingFrames => row_telemetry_ring_frames,
        ResourceField::AnalyzerFftSize => row_analyzer_fft_size,
        ResourceField::MaxMixChannels => row_max_mix_channels,
        ResourceField::MaxBuses => row_max_buses,
        ResourceField::MaxSendsPerChannel => row_max_sends_per_channel,
        ResourceField::PreparedImmutableBytes => row_prepared_immutable_bytes,
        ResourceField::MutableStateBytes => row_mutable_state_bytes,
        ResourceField::BufferScratchBytes => row_buffer_scratch_bytes,
        ResourceField::MaxHeldNotesPerTake => row_max_held_notes_per_take,
        ResourceField::MaxRecordedEventsPerTake => row_max_recorded_events_per_take,
        ResourceField::PredictedQuantumCostRatio => row_predicted_quantum_cost_ratio,
        ResourceField::CompiledEventShare => row_compiled_event_share,
        ResourceField::AuthoredRuntimeEventShare => row_authored_runtime_event_share,
        ResourceField::LiveEventShare => row_live_event_share,
        ResourceField::SessionEventShare => row_session_event_share,
        ResourceField::InternalEventShare => row_internal_event_share,
        ResourceField::ReleaseEventShare => row_release_event_share,
        ResourceField::ReleaseHoldCapacity => row_release_hold_capacity,
        ResourceField::PerformanceIngressCapacity => row_performance_ingress_capacity,
        ResourceField::SamplerSelectionZones => sampler_rows[0],
        ResourceField::SamplerSelectionWork => sampler_rows[1],
        ResourceField::SamplerSelectionPreparedBytes => sampler_rows[2],
        ResourceField::SamplerSelectionScratchBytes => sampler_rows[3],
        ResourceField::MaxInstructionsPerProgram => script_rows[0],
        ResourceField::MaxSourcesPerProgram => script_rows[1],
        ResourceField::MaxStateSlotsPerProgram => script_rows[2],
        ResourceField::MaxLocalsPerProgram => script_rows[3],
        ResourceField::MaxEvalStackDepth => script_rows[4],
        ResourceField::MaxArraysPerProgram => script_rows[5],
        ResourceField::MaxArrayElements => script_rows[6],
        ResourceField::MaxEmitsPerProgram => script_rows[7],
        ResourceField::ModMatrixSlotsPerVoice => script_rows[8],
        ResourceField::ScriptHostSlotsPerVoice => script_rows[9],
        ResourceField::MaxTrackedInputNotes => capture_rows[0],
        ResourceField::MaxCaptureSources => capture_rows[1],
        ResourceField::MaxCapturePasses => capture_rows[2],
        ResourceField::MaxPendingCaptureResults => capture_rows[3],
        ResourceField::MaxCaptureBytes => capture_rows[4],
        ResourceField::MaxAudioCaptureFrames => capture_rows[5],
        ResourceField::MaxProjectionTicks => capture_rows[6],
        ResourceField::CaptureLatenessAllowance => capture_rows[7],
    })
}

/// The per-program script rows, each attributed to the program that peaks.
fn script_rows(ir: &GraphIr, profile: &HostProfile) -> [ResourceRow; 10] {
    let script = profile.limits().script();
    let programs = &ir.declarations().programs;

    /// The peak of one per-program quantity, and the program that reaches it.
    fn peak<T: Copy + Ord>(
        programs: &[crate::ir::IrProgram],
        of: fn(&crate::ir::IrProgram) -> T,
        none: T,
    ) -> (T, IrObject) {
        programs
            .iter()
            .fold((none, IrObject::Plan), |best, program| {
                let value = of(program);
                if value > best.0 {
                    (value, IrObject::Program(program.id()))
                } else {
                    best
                }
            })
    }

    let (instructions, instructions_at) = peak(
        programs,
        crate::ir::IrProgram::instructions,
        InstructionCount::NONE,
    );
    let (sources, sources_at) = peak(programs, crate::ir::IrProgram::sources, SlotCount::NONE);
    let (state, state_at) = peak(programs, crate::ir::IrProgram::state_slots, SlotCount::NONE);
    let (locals, locals_at) = peak(programs, crate::ir::IrProgram::locals, SlotCount::NONE);
    let (stack, stack_at) = peak(
        programs,
        crate::ir::IrProgram::eval_stack_depth,
        SlotCount::NONE,
    );
    let (arrays, arrays_at) = peak(programs, crate::ir::IrProgram::arrays, SlotCount::NONE);
    let (elements, elements_at) = peak(
        programs,
        crate::ir::IrProgram::array_elements,
        SlotCount::NONE,
    );
    let (emits, emits_at) = peak(programs, crate::ir::IrProgram::emits, SlotCount::NONE);

    let row_max_instructions_per_program = ResourceRow::new(
        ResourceField::MaxInstructionsPerProgram,
        ResourceAmount::Instructions(instructions),
        ResourceAmount::Instructions(script.max_instructions_per_program()),
        instructions_at,
    );
    let row_max_sources_per_program = ResourceRow::new(
        ResourceField::MaxSourcesPerProgram,
        ResourceAmount::Slots(sources),
        ResourceAmount::Slots(script.max_sources_per_program()),
        sources_at,
    );
    let row_max_state_slots_per_program = ResourceRow::new(
        ResourceField::MaxStateSlotsPerProgram,
        ResourceAmount::Slots(state),
        ResourceAmount::Slots(script.max_state_slots_per_program()),
        state_at,
    );
    let row_max_locals_per_program = ResourceRow::new(
        ResourceField::MaxLocalsPerProgram,
        ResourceAmount::Slots(locals),
        ResourceAmount::Slots(script.max_locals_per_program()),
        locals_at,
    );
    let row_max_eval_stack_depth = ResourceRow::new(
        ResourceField::MaxEvalStackDepth,
        ResourceAmount::Slots(stack),
        ResourceAmount::Slots(script.max_eval_stack_depth()),
        stack_at,
    );
    let row_max_arrays_per_program = ResourceRow::new(
        ResourceField::MaxArraysPerProgram,
        ResourceAmount::Slots(arrays),
        ResourceAmount::Slots(script.max_arrays_per_program()),
        arrays_at,
    );
    let row_max_array_elements = ResourceRow::new(
        ResourceField::MaxArrayElements,
        ResourceAmount::Slots(elements),
        ResourceAmount::Slots(script.max_array_elements()),
        elements_at,
    );
    let row_max_emits_per_program = ResourceRow::new(
        ResourceField::MaxEmitsPerProgram,
        ResourceAmount::Slots(emits),
        ResourceAmount::Slots(script.max_emits_per_program()),
        emits_at,
    );
    // `SOUND-INV-027`: a modulation edge into a voice-scope parameter is one Mod Matrix
    // slot per voice. Installed voice-scope programs consume actual script host slots.
    // Both counts are admitted; the floor between their capacities is validated at
    // profile construction rather than here, as
    // `HOST-INV-017` wants the relation declared once.
    let (voice_slots, voice_slots_at) = ir.voice_modulation_slots();
    let row_mod_matrix_slots_per_voice = ResourceRow::new(
        ResourceField::ModMatrixSlotsPerVoice,
        ResourceAmount::Slots(voice_slots),
        ResourceAmount::Slots(script.mod_matrix_slots_per_voice()),
        voice_slots_at,
    );
    let (script_slots, script_slots_at) = ir.voice_script_slots();
    let row_script_host_slots_per_voice = ResourceRow::new(
        ResourceField::ScriptHostSlotsPerVoice,
        ResourceAmount::Slots(script_slots),
        ResourceAmount::Slots(script.script_host_slots_per_voice()),
        script_slots_at,
    );
    [
        row_max_instructions_per_program,
        row_max_sources_per_program,
        row_max_state_slots_per_program,
        row_max_locals_per_program,
        row_max_eval_stack_depth,
        row_max_arrays_per_program,
        row_max_array_elements,
        row_max_emits_per_program,
        row_mod_matrix_slots_per_voice,
        row_script_host_slots_per_voice,
    ]
}

/// The distinct event and boundary-release widths charged to renderer scratch.
#[derive(Debug, Clone, Copy)]
#[must_use]
pub(crate) struct ScratchWriteWidths {
    event: crate::quantities::WritesPerNote,
    boundary: crate::quantities::WritesPerNote,
}

impl ScratchWriteWidths {
    pub(crate) const fn new(
        event: crate::quantities::WritesPerNote,
        boundary: crate::quantities::WritesPerNote,
    ) -> Self {
        Self { event, boundary }
    }
}

/// The arena and the carries this plan needs, in bytes.
///
/// The carries are the one part that computes exactly: ADR-0001 clause 5 sizes both
/// at `maximum_block_size + Q` frames, and clause 6 primes the output one. The arena is
/// its **extent** in samples — ADR-0041 clause 13 — rather than a buffer count times the
/// quantum, because since that record its regions differ in width.
pub(crate) fn scratch_bytes(
    profile: &HostProfile,
    arena_samples: u64,
    scheduled_records: RecordCount,
    note_producer_ranges: impl Iterator<Item = crate::quantities::HeldNoteCount> + Clone,
    widths: ScratchWriteWidths,
    modulated_sample_positioned_rows: u32,
    voice_instances: crate::quantities::VoiceCount,
) -> PreparedBytes {
    let channels = profile.capabilities().channel_layout().channels() as u64;
    let carry_frames = profile
        .capabilities()
        .maximum_block_size()
        .as_u64()
        .saturating_add(u64::from(QUANTUM_FRAMES));
    let sample = size_of::<f32>() as u64;

    let buffers = arena_samples;
    // ADR-0001 reserves interleaved output and host input carry capacity.
    let carries = carry_frames.saturating_mul(channels).saturating_mul(2);

    // Preparation also allocates the event scratch and the per-quantum tally, and the
    // budget has to cover what preparation actually takes. The figure comes from the
    // module that allocates it, so admission and preparation cannot disagree: an earlier
    // revision counted only the audio buffers, so a raised `max_events_per_quantum` was
    // reported as fitting and then allocated past the budget.
    let events = crate::render::event_scratch_bytes(
        profile.limits().events().max_events_per_quantum(),
        profile.capabilities().maximum_block_size(),
    );

    // And the sample-positioned control scratch, for the same reason and from the same
    // module: it is sized by the per-quantum event capacity and by how many nodes the plan
    // schedules, neither of which this function is the authority on.
    let mut identity_indices: u32 = 0;
    for range in note_producer_ranges.clone() {
        identity_indices = identity_indices.saturating_add(range.get());
    }
    let controls = crate::render::timed_control_scratch_bytes(
        profile.limits().events().max_events_per_quantum(),
        scheduled_records,
        crate::quantities::HeldNoteCount::measured(identity_indices),
        widths.event,
        widths.boundary,
        modulated_sample_positioned_rows,
        voice_instances,
    );

    // And ADR-0047's two identity halves, both sized by the producer partition this plan
    // declares. Preparation allocates them, so the budget has to cover them: a plan
    // declaring a large polyphony would otherwise be reported as fitting and then allocate
    // past the ceiling, which is the defect the event scratch already taught this function.
    let identities = crate::render::identity_bytes(note_producer_ranges);

    PreparedBytes::measured(
        buffers
            .saturating_add(carries)
            .saturating_mul(sample)
            .saturating_add(events)
            .saturating_add(controls)
            .saturating_add(identities),
    )
}

/// The output node, if the plan has one, for attributing a layout row.
fn output_object(ir: &GraphIr) -> IrObject {
    ir.nodes()
        .iter()
        .find(|node| matches!(node.kind(), IrNodeKind::Output))
        .map_or(IrObject::Plan, |node| IrObject::Node(node.id()))
}

/// Turn a validated IR into the operations the renderer executes.
///
/// Lowering makes no structural decisions: [`crate::validate`] has already refused
/// every graph this could not express, and the execution order it produced is what
/// this walks. A check here would be a second authority on the same question.
///
/// It makes no *node* decisions either. What a kind declares — its ports, its controls,
/// its prepared data, its kernel, whether it may run in place — comes from
/// [`crate::node`], so this function is the same code for a plan of sines and a plan of
/// filters. That is ADR-0004 clause 2 one layer below the render loop.
struct Lowered {
    id: crate::plan::PlanId,
    ops: Vec<PlanOp>,
    /// Where each physical slot's samples live, indexed by `BufferSlot`.
    regions: Vec<crate::plan::BufferRegion>,
    /// Records the compiler added beyond the authored nodes, for the exact report.
    inserted: usize,
    compensation_history: u64,
    /// The first node that could not be prepared for this stream, if any.
    ///
    /// Carried out rather than returned early, because a refusal owes a report and the
    /// report is exact only once the schedule and the arena exist. `HOST-INV-006` admits
    /// no plan-shaped exception to that.
    fault: Option<CompileError>,
    prepared_nodes: Vec<PreparedNode>,
    node_timings: Vec<(NodeId, crate::node::NodeTiming)>,
    non_voice_state_nodes: Vec<(NodeId, crate::ir::ExecutionScope, NodeSlot)>,
    authored_state_nodes: Vec<(NodeId, crate::ir::ExecutionScope, NodeSlot)>,
    parameter_targets: Vec<ParameterTarget>,
    parameter_addresses: Vec<ParameterAddress>,
    taps: Vec<crate::plan::TapTarget>,
    tap_addresses: Vec<crate::plan::TapAddress>,
    /// The mix channels, in ascending node identity (`SOUND-INV-031`).
    channels: Vec<crate::plan::ChannelRecord>,
    /// The buses, in ascending strip identity (`SOUND-INV-034`).
    buses: Vec<crate::plan::BusRecord>,
    /// The sends, in ascending node identity (`SOUND-INV-034`).
    sends: Vec<crate::plan::SendRecord>,
    note_targets: Vec<NoteTarget>,
    note_addresses: Vec<NoteAddress>,
    note_magnitudes: Vec<NoteMagnitudeTarget>,
    prepared_tunings: Vec<crate::tuning::PreparedTuning>,
    prepared_samples: Vec<crate::sample::PreparedSample>,
    prepared_sampler_maps: Box<[crate::sample::prepared::PreparedSamplerMap]>,
    /// The first step of each instance group, and the voice-sum groups among them
    /// (ADR-0058).
    instance_groups: Vec<NodeSlot>,
    instance_group_owners: Vec<crate::plan::VoiceGroupIndex>,
    sum_groups: Vec<NodeSlot>,
    sum_group_owners: Vec<crate::plan::VoiceGroupIndex>,
    voice_identity_map: Vec<crate::plan::VoiceIdentityEntry>,
    /// How many leading operations are the modulation pre-pass (`SOUND-INV-027`).
    prepass: usize,
    /// Per-slot voice ownership for `PreviousQuantum` delayed modulation captures.
    delayed_modulation_voices: Vec<Option<crate::plan::VoiceInstanceIndex>>,
}

impl Lowered {
    /// How many samples the arena holds, which is what the report's scratch row is over.
    fn arena_samples(&self) -> usize {
        self.regions
            .iter()
            .map(|region| region.end())
            .max()
            .unwrap_or(0)
    }

    /// Attach the capacities admission copied in.
    fn into_plan(
        self,
        profile: &HostProfile,
        declarations: &PlanDeclarations,
        paths: crate::latency::PathLatencies,
    ) -> Result<CompiledPlan, storage::PreparationStorageError> {
        let storage = storage::StorageContext::new(storage::PreparationStage::Finalization);
        let capabilities = profile.capabilities();
        // A producer's position in the declaration **is** its `ProducerId`, so the ranges are
        // carried in declaration order and nothing else has to agree on a numbering.
        let mut note_producer_ranges =
            storage.reserve(declarations.note_producers.len(), "note ranges")?;
        let mut note_producer_holds =
            storage.reserve(declarations.note_producers.len(), "note holds")?;
        for producer in &declarations.note_producers {
            storage.push(
                &mut note_producer_ranges,
                producer.simultaneous_notes,
                "note ranges",
            )?;
            storage.push(
                &mut note_producer_holds,
                producer.simultaneous_holds,
                "note holds",
            )?;
        }
        let authored_sources = storage.copy(&declarations.authored_sources, "authored sources")?;
        let voice_group_grants = storage.copy(
            &declarations.voice_group_grants,
            "instrument producer grants",
        )?;
        // Validation has already refused a second one, so the first is the only one.
        let compiled_note_producer = declarations
            .note_producers
            .iter()
            .position(|producer| producer.compiled)
            .and_then(|index| u16::try_from(index).ok())
            .map(crate::identity::ProducerId::new);
        Ok(CompiledPlan::new(
            self.id,
            self.ops,
            self.regions,
            self.prepared_nodes,
            self.node_timings,
            self.non_voice_state_nodes,
            self.authored_state_nodes,
            self.parameter_targets,
            self.parameter_addresses,
            self.taps,
            self.tap_addresses,
            self.channels,
            self.buses,
            self.sends,
            self.note_targets,
            self.note_addresses,
            self.note_magnitudes,
            self.prepared_tunings,
            self.prepared_samples,
            declarations.delay_clock.clone(),
            self.prepared_sampler_maps,
            capabilities.channel_layout(),
            capabilities.sample_rate(),
            capabilities.maximum_block_size(),
            profile.limits().events().max_events_per_quantum(),
            profile.limits().events().shares().compiled_event_share(),
            note_producer_ranges,
            note_producer_holds,
            voice_group_grants,
            !declarations.voice_groups.is_empty(),
            authored_sources,
            compiled_note_producer,
            profile.limits().events().forward_event_horizon(),
            paths,
            declarations.stealing,
            self.instance_groups,
            self.instance_group_owners,
            self.sum_groups,
            self.sum_group_owners,
            self.voice_identity_map,
            self.prepass,
            self.delayed_modulation_voices,
        ))
    }
}

const fn instance_role(in_voice: bool, instance: usize) -> NodeRole {
    if in_voice {
        NodeRole::Local(VoiceInstanceIndex::measured(instance))
    } else {
        NodeRole::Global
    }
}

struct PlanPreparation<'a> {
    id: crate::plan::PlanId,
    sampler_maps: Vec<crate::sample::prepared::PreparedSamplerMap>,
    sampler_preparation: &'a mut dyn crate::sample::preparation::SamplerPreparation,
}

fn lower(
    ir: &GraphIr,
    profile: &HostProfile,
    validated: &Validated,
    warnings: &mut impl warning_storage::Collector,
    policy: ArenaPolicy,
    paths: &crate::latency::PathLatencies,
    preparation: PlanPreparation<'_>,
) -> Result<Lowered, storage::PreparationStorageError> {
    let PlanPreparation {
        id: plan_id,
        sampler_maps: mut prepared_sampler_maps,
        sampler_preparation,
    } = preparation;
    let rate = profile.capabilities().sample_rate();
    let mut state = Lowering::new(ir, validated, paths)?;
    let mut fault = None;
    let mut compensation_history = 0_u64;
    // Fixed primary indices preserve per-port incoming order and validator decisions.
    let lookup::PrimaryLookups {
        compensation,
        edges_into,
        converted,
        mut slots,
        mut node_slots,
        mut prepared_slots,
    } = lookup::PrimaryLookups::new(ir, validated, paths)?;
    let lowering_tables::Initial {
        mut parameter_targets,
        mut parameter_addresses,
        mut taps,
        mut tap_addresses,
        mut note_targets,
        mut note_addresses,
        mut instance_groups,
        mut instance_group_owners,
        mut sum_groups,
        mut sum_group_owners,
    } = lowering_tables::Initial::new(ir, paths)?;

    // SOUND-INV-034: keep bounded strip/send records until their IDs are resolved.
    let mut routing = routing::Pending::new(ir)?;
    // `SOUND-INV-025`: grouped plans instantiate each `InstrumentVoice` once per admitted
    // identity granted to that instrument; ungrouped plans instantiate once per global
    // identity index.
    let local_groups = ir.has_local_voice_groups();
    let voice_identity_map = crate::ir::voice_groups::build_identity_map(ir)?;
    let input_work::Work {
        mut voice_slots,
        mut aligned,
        mut compensation_sources,
        mut bound,
        additional: mut additional_inputs,
        mut outs,
    } = input_work::Work::new(ir, paths)?;
    // The voice-scope nodes whose output the scope's outside reads, summed below.
    let summed = voice_sum_sources(ir);
    // ADR-0058: a stealing plan sums even a single voice, so the taken voice has a sum step
    // to be faded on; and it records where each instance's steps begin.
    let steals = ir.declarations().stealing.steals();

    let sample_selection::SampleSelection {
        prepared_samples,
        sample_slots,
    } = sample_selection::SampleSelection::new(ir, plan_id)?;

    // `SOUND-INV-027`: the modulation sources are lowered first, in the validated order
    // among themselves, so their steps form the pre-pass the renderer runs ahead of the
    // quantum's positioned writes. Validation checks the source dependency closure can
    // run ahead of those writes; keeping its validated order preserves dependencies.
    // A plan with no modulation lowers in exactly the validated order, and its schedule
    // is unchanged.
    let (order, sources) = lowering_tables::walk_order(ir, validated)?;
    // The modulation steps for targets outside the pre-pass, gathered as their rows are
    // built and spliced in after the last source's step; the steps for targets inside it
    // are inserted ahead of the target's own step as it is lowered.
    let modulation_work::Work {
        deferred: mut deferred_modulations,
        mut landing,
    } = modulation_work::Work::new(ir)?;
    let mut prepass_end: Option<usize> = None;

    for (position, id) in order.iter().enumerate() {
        if position == sources {
            prepass_end = Some(state.ops.len());
        }
        let Some(kind) = ir.node(*id).map(|node| node.kind()) else {
            continue;
        };
        let processing_rate = ir
            .scope_of(*id)
            .map_or(crate::oversampling::InstrumentRate::Base, |scope| {
                ir.scope_rate(scope)
            });
        state.rate = processing_rate;
        let Some(descriptor) = ir.descriptor(kind) else {
            lower_output(ir, profile, validated, warnings, &mut state, &slots, *id)?;
            continue;
        };
        let scope = ir
            .scope_of(*id)
            .unwrap_or(crate::ir::ExecutionScope::Global);
        let in_voice = scope.is_voice();
        let instances =
            usize::try_from(ir.scope_voice_instances(scope).get()).unwrap_or(usize::MAX);
        let voice_group = if local_groups {
            match scope {
                crate::ir::ExecutionScope::InstrumentVoice(instrument) => {
                    crate::ir::voice_groups::group_index_of(ir, instrument)
                }
                _ => None,
            }
        } else {
            None
        };
        let logical_instance = |local: usize| -> usize {
            crate::ir::voice_groups::logical_identity_of(ir, scope, local).unwrap_or(local)
        };

        let mut context = node::PrepareContext {
            base_rate: rate,
            rate: processing_rate.effective(rate).unwrap_or(rate),
            ir,
            samples: &sample_slots,
            plan: plan_id,
            tuning: ir.scope_of(*id).and_then(|scope| ir.tuning_of(scope)),
            sampler_maps: &mut prepared_sampler_maps,
            sampler_preparation,
        };
        let prepared = match node::prepare(*id, kind, &mut context) {
            Ok(prepared) => prepared,
            Err(error) => {
                // The schedule is still built, with silence where the node would have
                // been, so the arena and the report describe a plan of the right shape.
                // Nothing renders it: the outcome carries the refusal.
                fault = fault.or(Some(error));
                PreparedNode::Silence
            }
        };
        // One prepared record, whatever the instance count: shared, never cloned.
        let prepared_slot = state.prepare(prepared)?;
        let _ = prepared_slots.insert(*id, prepared_slot)?;
        // The declaration's timing at this rate, kept per node for the diagnostics reader
        // (`SOUND-INV-033`); the walk is in ascending identity, so the table is too.
        if let Some(authored) = ir.node(*id) {
            state.add_timing((*id, ir.timing(authored, rate)))?;
        }
        // ADR-0041 clause 5: the channel count is a property of the port, so the width of
        // the region the node writes comes from the port table rather than from the
        // stream. Every authored kind declares a mono output today; asking the port is
        // what makes that a fact about the node rather than an assumption here.
        let out_layout = descriptor
            .ports
            .iter()
            .find(|port| port.direction() == crate::validate::PortDirection::Output)
            .map_or(ChannelLayout::Mono, |port| port.layout());

        // Resolve every source/widening first, then schedule each compensation cable's
        // instances contiguously. These groups own reset state just like authored voice
        // nodes; compensation after a voice sum is shared and receives no steal reset.
        aligned.begin_node(*id)?;
        for port in descriptor
            .ports
            .iter()
            .filter(|port| port.direction() == crate::validate::PortDirection::Input)
        {
            for (edge, from, outlet) in edges_into.get(&(*id, port.id()))?.unwrap_or(&[]) {
                let Some(frames) = compensation.get(edge) else {
                    continue;
                };
                compensation_sources.clear();
                for instance in 0..instances {
                    let source = match voice_slots.get(from)? {
                        Some(per_instance) if in_voice => per_instance.get(instance).copied(),
                        _ => slots.get(from).copied(),
                    }
                    .and_then(|base| ir.routed_output(*from, *outlet, base));
                    if let Some(source) = source {
                        compensation_sources.push((
                            instance,
                            match converted.get(edge) {
                                Some(conversion) => state.widen(
                                    source,
                                    port.layout(),
                                    *edge,
                                    *conversion,
                                    instance_role(in_voice, logical_instance(instance)),
                                    warnings,
                                )?,
                                None => source,
                            },
                        ))?;
                    }
                }
                let len = match frames
                    .as_usize()
                    .and_then(|n| n.checked_mul(processing_rate.factor()))
                {
                    Some(len) => len,
                    None => {
                        fault = fault.or(Some(CompileError::LatencyUnrepresentable {
                            node: *id,
                            frames: *frames,
                        }));
                        0
                    }
                };
                let mut buffers = aligned.begin(*edge)?;
                for (instance, source) in compensation_sources.rows().iter().copied() {
                    let prepared = state.prepare(PreparedNode::Latency { frames: len })?;
                    let (slot, buffer) = state.schedule(
                        &node::latency_descriptor(),
                        prepared,
                        crate::node::kernels::pair_inputs(Some(source), None),
                        port.layout(),
                        instance_role(in_voice, logical_instance(instance)),
                    )?;
                    if in_voice && buffers.is_empty() {
                        lowering_tables::push(
                            &mut instance_groups,
                            slot,
                            lowering_tables::Role::InstanceGroups,
                        )?;
                        if let Some(group) = voice_group {
                            lowering_tables::push(
                                &mut instance_group_owners,
                                group,
                                lowering_tables::Role::InstanceGroupOwners,
                            )?;
                        }
                    }
                    buffers.push(buffer)?;
                    state.record_inserted()?;
                    compensation_history = compensation_history.saturating_add(
                        frames
                            .as_u64()
                            .saturating_mul(port.layout().channels() as u64)
                            .saturating_mul(u64::from(processing_rate.multiplier()))
                            .saturating_mul(size_of::<f32>() as u64),
                    );
                }
                buffers.finish();
            }
        }

        // Every instance's inputs are resolved — and any widening scheduled — **before** the
        // first instance step, and every accumulate after the last, so the instance steps
        // occupy contiguous state slots: a parameter target and an instance group address
        // instance `k` as `first + k`, and an inserted step between two instances would be
        // what instance `k` addressed. An independent read built exactly that.
        bound.clear();
        additional_inputs.clear();
        outs.clear();
        for instance in 0..instances {
            // Inputs in the order the node declares them, so port identity — not edge
            // order, and not declaration order — decides which slot a kernel reads first.
            // A source in the voice scope is read from the **same instance**; a source
            // outside it is the one shared buffer every instance reads.
            let mut inputs = [None; MAX_INPUTS];
            // The cables a summed port adds after its first, each already the port's layout
            // (`SOUND-INV-031`); accumulated into the node's own output once its step exists.
            let additional_start = additional_inputs.mark();
            let declared = descriptor
                .ports
                .iter()
                .filter(|port| port.direction() == crate::validate::PortDirection::Input);
            for (index, port) in declared.enumerate() {
                let arrivals = if matches!(kind, IrNodeKind::FeedbackDelay) {
                    &[][..]
                } else {
                    edges_into.get(&(*id, port.id()))?.unwrap_or(&[])
                };
                let mut source = None;
                for (edge, from, outlet) in arrivals {
                    if let Some(buffer) = aligned
                        .get(edge)?
                        .and_then(|buffers| buffers.get(instance))
                        .copied()
                    {
                        input_work::resolve(&mut source, &mut additional_inputs, buffer)?;
                        continue;
                    }
                    let buffer = match voice_slots.get(from)? {
                        // Only a consumer inside the scope reads a voice-scope source
                        // per instance; one outside it reads what the scope's outside
                        // reads — the voice sum, which is what `slots` holds for it.
                        Some(per_instance) if in_voice => per_instance.get(instance).copied(),
                        _ => slots.get(from).copied(),
                    }
                    .and_then(|base| ir.routed_output(*from, *outlet, base));
                    let Some(buffer) = buffer else {
                        continue;
                    };
                    // `SOUND-INV-014`: a narrower signal reaching a declared wider input is
                    // widened by a scheduled conversion, exactly as one reaching the output
                    // is, on the validator's record of the edge.
                    let buffer = match converted.get(edge) {
                        Some(conversion) => state.widen(
                            buffer,
                            port.layout(),
                            *edge,
                            *conversion,
                            instance_role(in_voice, logical_instance(instance)),
                            warnings,
                        )?,
                        None => buffer,
                    };
                    input_work::resolve(&mut source, &mut additional_inputs, buffer)?;
                    if port.fan_in() == crate::validate::FanIn::One {
                        break;
                    }
                }
                if let Some(entry) = inputs.get_mut(index) {
                    *entry = source;
                }
            }
            bound.push(input_work::BoundInput {
                inputs,
                additional: additional_inputs.span_from(additional_start)?,
            })?;
        }
        let mut first_node = None;
        for (instance, input) in bound.rows().iter().enumerate() {
            let (node_slot, out) = state.schedule(
                &descriptor,
                prepared_slot,
                input.inputs,
                out_layout,
                instance_role(in_voice, logical_instance(instance)),
            )?;
            let first = *first_node.get_or_insert(node_slot);
            // The contiguity the addressing relies on, held rather than assumed: a step
            // scheduled between two instances is a compiler defect, refused here.
            if node_slot.index() != first.index().saturating_add(outs.len()) {
                fault = fault.or(Some(CompileError::DestinationWithoutSlot { node: *id }));
            }
            outs.push(out)?;
        }
        // `SOUND-INV-031`: each instance's own step seeded its output with the first cable;
        // every further cable is accumulated into that region, in identity order, by the
        // voice sum's own step. Linear, in float, unclamped.
        for (instance, (input, out)) in input_work::paired(&bound, &outs)?.enumerate() {
            for source in additional_inputs.slice(input.additional)?.iter().copied() {
                let accumulate = node::accumulate_descriptor();
                let accumulate_prepared = state.prepare(node::prepare_copy())?;
                let _ = state.schedule_into(
                    &accumulate,
                    accumulate_prepared,
                    crate::node::kernels::pair_inputs(Some(source), Some(out)),
                    out_layout,
                    out,
                    instance_role(in_voice, logical_instance(instance)),
                )?;
                state.record_inserted()?;
            }
        }
        let Some(node_slot) = first_node else {
            continue;
        };
        let _ = node_slots.insert(*id, node_slot)?;
        if in_voice {
            voice_slots.insert(*id, outs.rows())?;
            lowering_tables::push(
                &mut instance_groups,
                node_slot,
                lowering_tables::Role::InstanceGroups,
            )?;
            if let Some(group) = voice_group {
                lowering_tables::push(
                    &mut instance_group_owners,
                    group,
                    lowering_tables::Role::InstanceGroupOwners,
                )?;
            }
        }
        // What the scope's outside reads: the one output where there is one instance, and
        // the **voice sum** where there are several — instance 0 copied into a sum region,
        // every later instance accumulated into it. The sum is inserted work, and is only
        // inserted where something outside the scope reads the node.
        let outside_reads = if in_voice {
            if (instances > 1 || steals) && summed.binary_search(id).is_ok() {
                let mut first_sum_slot = None;
                for (index, port) in descriptor
                    .ports
                    .iter()
                    .filter(|p| p.direction() == crate::validate::PortDirection::Output)
                    .enumerate()
                {
                    let region = state.reserve_output(port.layout())?;
                    first_sum_slot.get_or_insert(region);
                    for (instance, base) in outs.rows().iter().enumerate() {
                        let out = BufferSlot::new(base.index() + index);
                        let (kernel, inputs) = if instance == 0 {
                            (
                                node::copy_descriptor(),
                                crate::node::kernels::pair_inputs(Some(out), None),
                            )
                        } else {
                            (
                                node::accumulate_descriptor(),
                                crate::node::kernels::pair_inputs(Some(out), Some(region)),
                            )
                        };
                        let lane = ir
                            .scope_of(*id)
                            .and_then(|scope| ir.unison_lane(scope, logical_instance(instance)));
                        let prepared = state.prepare(
                            lane.filter(|lane| {
                                lane.pan != [crate::quantities::Gain::UNITY; 2]
                                    && port.layout() == ChannelLayout::Stereo
                            })
                            .map_or_else(node::prepare_copy, |lane| PreparedNode::UnisonSum {
                                pan: lane.pan.map(crate::quantities::Gain::as_f32),
                            }),
                        )?;
                        let step = state.schedule_into(
                            &kernel,
                            prepared,
                            inputs,
                            port.layout(),
                            region,
                            NodeRole::SharedSum,
                        )?;
                        state.record_inserted()?;
                        if instance == 0 {
                            lowering_tables::push(
                                &mut instance_groups,
                                step,
                                lowering_tables::Role::InstanceGroups,
                            )?;
                            lowering_tables::push(
                                &mut sum_groups,
                                step,
                                lowering_tables::Role::SumGroups,
                            )?;
                            if let Some(group) = voice_group {
                                lowering_tables::push(
                                    &mut instance_group_owners,
                                    group,
                                    lowering_tables::Role::InstanceGroupOwners,
                                )?;
                                lowering_tables::push(
                                    &mut sum_group_owners,
                                    group,
                                    lowering_tables::Role::SumGroupOwners,
                                )?;
                            }
                        }
                    }
                }
                first_sum_slot
            } else {
                outs.rows().first().copied()
            }
        } else {
            outs.rows().first().copied()
        };
        let outside_reads = if let Some(base) = outside_reads
            && processing_rate != crate::oversampling::InstrumentRate::Base
            && summed.binary_search(id).is_ok()
        {
            state.rate = crate::oversampling::InstrumentRate::Base;
            let mut first = None;
            let converter = node::decimator_descriptor();
            for (index, port) in descriptor
                .ports
                .iter()
                .filter(|port| port.direction() == crate::validate::PortDirection::Output)
                .enumerate()
            {
                let source = BufferSlot::new(base.index() + index);
                let prepared = state.prepare(PreparedNode::Decimator(processing_rate))?;
                let (_, out) = state.schedule(
                    &converter,
                    prepared,
                    crate::node::kernels::pair_inputs(Some(source), None),
                    port.layout(),
                    NodeRole::SharedSum,
                )?;
                state.record_inserted()?;
                first.get_or_insert(out);
            }
            first
        } else {
            outside_reads
        };
        if let Some(out) = outside_reads {
            let _ = slots.insert(*id, out)?;
        }

        // One addressable slot per control, and one **row per instance** of the node behind
        // it, grouped: a write to the slot fans out over the group, and a note's magnitude
        // lands on the row of its own instance (`P06-S001`). A not-modulatable control
        // compiles to no slot at all (`SOUND-INV-023`).
        //
        // `SOUND-INV-027`: the modulation steps into each row, one per edge landing on the
        // control, the last of them marked so the row composes once. A source in the voice
        // scope is read from the row's own instance; one outside it is read from the buffer
        // every instance shares. A step for a control of a modulation source is inserted
        // ahead of the source's own steps in the pre-pass; a step for any other control is
        // deferred and spliced in after the last source.
        let is_source = ir.is_modulation_source(*id);
        let mut own_modulations = modulation_work::OwnInsertions::new(state.ops.len(), instances);
        for spec in &descriptor.controls {
            if !spec.law.admits_writes() {
                continue;
            }
            let slot = ParameterSlot::new(plan_id, parameter_targets.len());
            landing.select(*id, spec.parameter)?;
            for instance in 0..instances {
                let row = parameter_targets.len().saturating_add(instance);
                for (position, modulation) in landing.rows().iter().enumerate() {
                    let is_last = position + 1 == landing.rows().len();
                    let step = match modulation.source_kind() {
                        crate::ir::IrModulationSource::Signal {
                            node: source,
                            port: outlet,
                            timing: crate::ir::ModulationTiming::CurrentQuantum,
                        } => {
                            let buffer = match voice_slots.get(&source)? {
                                Some(per_instance) => per_instance.get(instance).copied(),
                                None => slots.get(&source).copied(),
                            }
                            .and_then(|base| ir.routed_output(source, outlet, base));
                            let Some(buffer) = buffer else {
                                continue;
                            };
                            crate::plan::ModulationStep::new(
                                buffer,
                                row,
                                modulation.depth().amount(),
                                is_last,
                            )
                        }
                        crate::ir::IrModulationSource::Signal {
                            node: source,
                            timing: crate::ir::ModulationTiming::PreviousQuantum,
                            ..
                        } => {
                            let Some(base_slot) = delayed_base_slot(ir, modulation.id()) else {
                                fault = fault.or(Some(CompileError::DestinationWithoutSlot {
                                    node: source,
                                }));
                                continue;
                            };
                            let src_instance = if ir
                                .scope_of(source)
                                .is_some_and(crate::ir::ExecutionScope::is_voice)
                            {
                                instance
                            } else {
                                0
                            };
                            crate::plan::ModulationStep::new_delayed(
                                crate::plan::DelayedModulationSlot::new(
                                    base_slot.saturating_add(src_instance),
                                ),
                                row,
                                modulation.depth().amount(),
                                is_last,
                            )
                        }
                        crate::ir::IrModulationSource::Parameter {
                            node: src_node,
                            parameter: src_param,
                            read,
                        } => {
                            let Some(src_base) =
                                parameter_row_base(ir, &order, src_node, src_param)
                            else {
                                fault = fault.or(Some(CompileError::DestinationWithoutSlot {
                                    node: src_node,
                                }));
                                continue;
                            };
                            let src_instance = if ir
                                .scope_of(src_node)
                                .is_some_and(crate::ir::ExecutionScope::is_voice)
                            {
                                instance
                            } else {
                                0
                            };
                            crate::plan::ModulationStep::new_parameter(
                                crate::plan::ParameterRow::new(
                                    plan_id,
                                    src_base.saturating_add(src_instance),
                                ),
                                read,
                                row,
                                modulation.depth().amount(),
                                is_last,
                            )
                        }
                    };
                    if is_source {
                        own_modulations.insert(&mut state, step)?;
                    } else {
                        deferred_modulations.push(step)?;
                    }
                }
            }
            for instance in 0..instances {
                lowering_tables::push(
                    &mut parameter_targets,
                    ParameterTarget {
                        processing_rate,
                        unison: ir
                            .scope_of(*id)
                            .and_then(|scope| ir.unison_lane(scope, logical_instance(instance))),
                        voice_group,
                        sampler_cut: if spec.control == crate::node::kernels::SAMPLER_TRIGGER
                            && ir.sampler_in_direct_note_island(*id)
                        {
                            crate::plan::SamplerTransportCut::DirectIsland
                        } else {
                            crate::plan::SamplerTransportCut::Legacy
                        },
                        sampler_map: match prepared {
                            crate::node::kernels::PreparedNode::Sampler { map, .. }
                            | crate::node::kernels::PreparedNode::NoteSampler { map, .. }
                                if spec.control == crate::node::kernels::SAMPLER_TRIGGER =>
                            {
                                Some(map)
                            }
                            _ => None,
                        },
                        write_policy: if spec.control == crate::node::kernels::SAMPLER_TRIGGER
                            && ir.sampler_requires_context(*id)
                        {
                            crate::plan::ParameterWritePolicy::NoteContext
                        } else {
                            crate::plan::ParameterWritePolicy::Scalar
                        },
                        controller: spec.controller,
                        node: NodeSlot::new(node_slot.index().saturating_add(instance)),
                        control: spec.control,
                        law: spec.law,
                        unit: spec.default.unit(),
                        smoothing: spec.smoothing,
                        instances: crate::quantities::VoiceCount::measured(
                            u32::try_from(instances).unwrap_or(u32::MAX),
                        ),
                        // The value the node was prepared with; the declaration's resting value
                        // where the prepared record carries none — a gate released, a velocity full.
                        base: crate::node::kernels::authored_value(&prepared, spec.control)
                            .unwrap_or(spec.default.as_parameter_value()),
                        rate: spec.rate,
                    },
                    lowering_tables::Role::Parameters,
                )?;
            }
            lowering_tables::push(
                &mut parameter_addresses,
                ParameterAddress {
                    node: *id,
                    parameter: spec.parameter,
                    slot,
                },
                lowering_tables::Role::ParameterAddresses,
            )?;
        }
        // `SOUND-INV-031`: a channel record with the slots its three controls compile to;
        // its identity is minted below, once every channel is known. `SOUND-INV-034`: the
        // same strip in a bus scope is the bus's, and a send keeps its level's slot.
        let slot_of = |parameter: crate::ir::ParameterId| {
            parameter_addresses
                .iter()
                .rev()
                .find(|address| address.node == *id && address.parameter == parameter)
                .map(|address| address.slot)
        };
        if matches!(kind, IrNodeKind::Channel { .. }) {
            match (
                slot_of(crate::ir::parameters::CHANNEL_FADER),
                slot_of(crate::ir::parameters::CHANNEL_PAN),
                slot_of(crate::ir::parameters::CHANNEL_MUTE),
                ir.scope_of(*id),
            ) {
                (Some(fader), Some(pan), Some(mute), Some(crate::ir::ExecutionScope::Bus(tag))) => {
                    routing.push_bus_strip((*id, tag, [fader, pan, mute]))?;
                }
                (
                    Some(fader),
                    Some(pan),
                    Some(mute),
                    Some(crate::ir::ExecutionScope::Channel(tag)),
                ) => {
                    routing.push_channel(crate::plan::ChannelRecord {
                        id: crate::plan::ChannelId::new(plan_id, routing.channel_count()),
                        tag,
                        node: *id,
                        fader,
                        pan,
                        mute,
                    })?;
                }
                _ => fault = fault.or(Some(CompileError::DestinationWithoutSlot { node: *id })),
            }
        }
        let send_slots = match kind {
            IrNodeKind::Send { .. } => Some((
                slot_of(crate::ir::parameters::SEND_LEVEL),
                slot_of(crate::ir::parameters::SEND_MUTE),
                false,
            )),
            IrNodeKind::PostFaderSend { .. } => Some((
                slot_of(crate::ir::parameters::POST_FADER_SEND_LEVEL),
                slot_of(crate::ir::parameters::POST_FADER_SEND_MUTE),
                true,
            )),
            _ => None,
        };
        if let Some((level, mute, post_fader)) = send_slots {
            match (level, mute, ir.scope_of(*id)) {
                (Some(level), Some(mute), Some(scope)) => {
                    routing.push_send((*id, scope, post_fader, level, mute))?;
                }
                _ => fault = fault.or(Some(CompileError::DestinationWithoutSlot { node: *id })),
            }
        }
        // `SOUND-INV-022`: the kind's declared taps, one row per instance, each naming that
        // instance's step and its output region — present in the plan whether or not anything
        // will subscribe. The address records instance 0's slot and the contiguous instance
        // count so callers can resolve either instance 0 or any specific voice instance.
        // The region is the lowering's virtual slot here; the arena's mapping resolves it below.
        for tap in crate::node::declaration(kind).map_or(&[][..], |declared| declared.taps) {
            let slot = crate::plan::TapSlot::new(plan_id, taps.len());
            let instances = crate::quantities::VoiceCount::measured(
                u32::try_from(outs.rows().len()).unwrap_or(u32::MAX),
            );
            for (instance, out) in outs.rows().iter().enumerate() {
                lowering_tables::push(
                    &mut taps,
                    crate::plan::TapTarget {
                        node: NodeSlot::new(node_slot.index().saturating_add(instance)),
                        region: *out,
                        data: tap.data,
                        rate: processing_rate,
                        bytes_per_quantum: crate::quantities::QuantumBytes::measured(
                            (out_layout.channels() as u64)
                                .saturating_mul(processing_rate.quantum() as u64)
                                .saturating_mul(size_of::<f32>() as u64),
                        ),
                    },
                    lowering_tables::Role::Taps,
                )?;
            }
            lowering_tables::push(
                &mut tap_addresses,
                crate::plan::TapAddress {
                    node: *id,
                    port: tap.port,
                    slot,
                    instances,
                },
                lowering_tables::Role::TapAddresses,
            )?;
        }

        // A playable node gets one note slot. The control it names is the kind's, so a
        // caller plays the node and never learns which control being played moves — which
        // is what lets Phase 6's voice pool address a voice without knowing its graph.
        if let Some(control) = descriptor.note_control {
            // The gate's own parameter slot, which its edges are composed through: the first
            // row of the control's group, the renderer adding the instance. Absent only if
            // the gate declared itself not-modulatable, which the declaration tests forbid
            // for a note control; refused rather than played around.
            let Some(parameter) = parameter_addresses
                .iter()
                .rev()
                .find(|address| address.node == *id)
                .and_then(|_| {
                    parameter_targets
                        .iter()
                        .position(|target| target.node == node_slot && target.control == control)
                })
                .map(|index| ParameterSlot::new(plan_id, index))
            else {
                fault = fault.or(Some(CompileError::DestinationWithoutSlot { node: *id }));
                continue;
            };
            let slot = NoteSlot::new(plan_id, note_targets.len());
            lowering_tables::push(
                &mut note_targets,
                NoteTarget {
                    articulation: ir
                        .scope_of(*id)
                        .map(|scope| ir.scope_allocation(scope))
                        .unwrap_or_default()
                        .articulation(),
                    delivery: if descriptor.controls.iter().any(|spec| {
                        spec.control == control
                            && spec.magnitude == Some(crate::node::NoteMagnitude::Trigger)
                    }) {
                        crate::plan::NoteGateDelivery::TriggerMagnitude
                    } else {
                        crate::plan::NoteGateDelivery::ScalarGate
                    },
                    scope_instrument: if let Some(crate::ir::ExecutionScope::InstrumentVoice(
                        instrument,
                    )) = ir.scope_of(*id)
                    {
                        Some(instrument)
                    } else if ir.declarations().voice_groups.is_empty() {
                        None
                    } else {
                        return Err(storage::PreparationStorageError::Capacity {
                            stage: storage::PreparationStage::LoweringTables,
                            role: "instrument note target scope",
                        });
                    },
                    node: node_slot,
                    control,
                    parameter,
                    // Filled by note binding below, which needs every node scheduled
                    // before it can collect a scope's destinations: a played node may be
                    // lowered before the oscillator its key reaches.
                    magnitudes: crate::plan::NoteMagnitudeRange::EMPTY,
                },
                lowering_tables::Role::Notes,
            )?;
            lowering_tables::push(
                &mut note_addresses,
                NoteAddress { node: *id, slot },
                lowering_tables::Role::NoteAddresses,
            )?;
        }
    }

    drop(landing);
    drop((
        aligned,
        compensation_sources,
        bound,
        additional_inputs,
        outs,
    ));
    // `SOUND-INV-021`'s binding, and it runs here rather than inside the walk because a
    // scope's destinations are only complete once every node of that scope is scheduled.
    let note_binding::Output {
        note_magnitudes,
        prepared_tunings,
        fault: binding_fault,
    } = note_binding::Inputs {
        ir,
        plan_id,
        node_slots: &node_slots,
        prepared_slots: &prepared_slots,
        parameter_targets: &parameter_targets,
        note_addresses: &note_addresses,
    }
    .bind(&mut note_targets)?;
    fault = fault.or(binding_fault);

    // `SOUND-INV-027`: the pre-pass is the sources' steps, their own compositions, and then
    // every composition into a target outside it — all before the first main-walk step.
    let prepass_end = prepass_end.unwrap_or(state.ops.len());
    let prepass = prepass_end.saturating_add(deferred_modulations.len());
    for (offset, step) in deferred_modulations.into_operations().enumerate() {
        state.insert_op(prepass_end.saturating_add(offset), step)?;
    }

    let routing::Output {
        channels,
        buses,
        sends,
        fault: routing_fault,
    } = routing.finish(ir, plan_id)?;
    fault = fault.or(routing_fault);

    // Capture boundaries after every graph read. The arena includes these reads when
    // deciding liveness and in-place reuse; history itself is outside the arena.
    for id in &order {
        if ir.node(*id).map(|node| node.kind()) != Some(IrNodeKind::FeedbackDelay) {
            continue;
        }
        let Some((edge, from, outlet)) = edges_into
            .get(&(*id, PortId::FIRST))?
            .and_then(|arrivals| arrivals.first())
        else {
            continue;
        };
        let (Some(mut source), Some(node)) = (
            slots
                .get(from)
                .copied()
                .and_then(|base| ir.routed_output(*from, *outlet, base)),
            node_slots.get(id).copied(),
        ) else {
            fault = fault.or(Some(CompileError::DestinationWithoutSlot { node: *id }));
            continue;
        };
        if let Some(conversion) = converted.get(edge) {
            source = state.widen(
                source,
                ChannelLayout::Stereo,
                *edge,
                *conversion,
                NodeRole::Global,
                warnings,
            )?;
        }
        state.push_op(PlanOp::FeedbackWrite { node, source })?;
    }

    let delayed_count = delayed_capture_count(ir);
    let mut delayed_modulation_voices = if delayed_count == 0 {
        Vec::new()
    } else {
        storage::StorageContext::new(storage::PreparationStage::LoweringSchedule)
            .reserve(delayed_count, "delayed modulation voices")?
    };
    let mut next_delayed_slot = 0_usize;
    for modulation in ir.modulations() {
        let crate::ir::IrModulationSource::Signal {
            node: source,
            port: outlet,
            timing: crate::ir::ModulationTiming::PreviousQuantum,
        } = modulation.source_kind()
        else {
            continue;
        };
        let src_scope = ir
            .scope_of(source)
            .unwrap_or(crate::ir::ExecutionScope::Global);
        let is_voice = src_scope.is_voice();
        let src_instances =
            usize::try_from(ir.scope_voice_instances(src_scope).get()).unwrap_or(usize::MAX);
        for src_inst in 0..src_instances {
            let buffer = match voice_slots.get(&source)? {
                Some(per_instance) => per_instance.get(src_inst).copied(),
                None => slots.get(&source).copied(),
            }
            .and_then(|base| ir.routed_output(source, outlet, base));
            let Some(buffer) = buffer else {
                fault = fault.or(Some(CompileError::DestinationWithoutSlot { node: source }));
                continue;
            };
            state.push_op(PlanOp::CaptureModulation {
                slot: crate::plan::DelayedModulationSlot::new(next_delayed_slot),
                source: buffer,
            })?;
            let logical_owner = if is_voice {
                crate::ir::voice_groups::logical_identity_of(ir, src_scope, src_inst)
                    .map(crate::plan::VoiceInstanceIndex::measured)
            } else {
                None
            };
            storage::StorageContext::new(storage::PreparationStage::LoweringSchedule).push(
                &mut delayed_modulation_voices,
                logical_owner,
                "delayed modulation voices",
            )?;
            next_delayed_slot = next_delayed_slot.saturating_add(1);
        }
    }
    drop(voice_slots);

    // ADR-0005: lowering emits one buffer per value; the arena decides which of them
    // share storage, once, here. The render loop reads slot indices and learns nothing
    // about it.
    // ADR-0005 clause 6: a tapped value is read after the schedule, so its region stays
    // live to the end of the quantum. The taps' virtual slots are what the arena pins.
    let tapped = lowering_tables::tap_reads(&taps)?;
    let assignment = arena::assign(&state.ops, &state.widths, policy, &tapped)?;
    arena::rewrite(&mut state.ops, &assignment.mapping, &assignment.regions);
    // The same mapping the operations were rewritten through, so a tap names the physical
    // region the node's output actually occupies.
    for tap in &mut taps {
        if let Some(physical) = assignment.mapping.get(tap.region.index()).copied() {
            tap.region = physical;
        }
    }

    let (authored_state_nodes, non_voice_state_nodes) =
        lowering_tables::state_rows(ir, &node_slots)?;

    Ok(Lowered {
        id: plan_id,
        ops: state.ops,
        regions: assignment.regions,
        inserted: state.inserted,
        compensation_history,
        fault,
        prepared_nodes: state.prepared_nodes,
        node_timings: state.node_timings,
        non_voice_state_nodes,
        authored_state_nodes,
        instance_groups,
        instance_group_owners,
        sum_groups,
        sum_group_owners,
        voice_identity_map,
        parameter_targets,
        parameter_addresses,
        taps,
        tap_addresses,
        channels,
        buses,
        sends,
        note_targets,
        note_addresses,
        note_magnitudes,
        prepared_tunings,
        prepared_samples,
        // A refused lowering may hold fewer maps than its reserved capacity. Nothing
        // can render that table; drop it cold instead of allocating to shrink it.
        prepared_sampler_maps: if fault.is_some() {
            Box::default()
        } else {
            prepared_sampler_maps.into_boxed_slice()
        },
        prepass,
        delayed_modulation_voices,
    })
}

fn delayed_capture_count(ir: &GraphIr) -> usize {
    let mut total = 0_usize;
    for modulation in ir.modulations() {
        if let crate::ir::IrModulationSource::Signal {
            node,
            timing: crate::ir::ModulationTiming::PreviousQuantum,
            ..
        } = modulation.source_kind()
        {
            let count = ir.scope_of(node).map_or(1, |scope| {
                usize::try_from(ir.scope_voice_instances(scope).get()).unwrap_or(usize::MAX)
            });
            total = total.saturating_add(count);
        }
    }
    total
}

fn delayed_base_slot(ir: &GraphIr, target_id: crate::ir::ModulationId) -> Option<usize> {
    let mut slot = 0_usize;
    for modulation in ir.modulations() {
        if let crate::ir::IrModulationSource::Signal {
            node,
            timing: crate::ir::ModulationTiming::PreviousQuantum,
            ..
        } = modulation.source_kind()
        {
            if modulation.id() == target_id {
                return Some(slot);
            }
            let count = ir.scope_of(node).map_or(1, |scope| {
                usize::try_from(ir.scope_voice_instances(scope).get()).unwrap_or(usize::MAX)
            });
            slot = slot.saturating_add(count);
        }
    }
    None
}

fn parameter_row_base(
    ir: &GraphIr,
    order: &[NodeId],
    target_node: NodeId,
    target_param: crate::ir::ParameterId,
) -> Option<usize> {
    let mut base = 0_usize;
    for &id in order {
        let node = ir.node(id)?;
        let Some(descriptor) = ir.descriptor(node.kind()) else {
            continue;
        };
        let instances =
            usize::try_from(ir.scope_voice_instances(node.scope()).get()).unwrap_or(usize::MAX);
        for spec in &descriptor.controls {
            if !spec.law.admits_writes() {
                continue;
            }
            if id == target_node && spec.parameter == target_param {
                return Some(base);
            }
            base = base.saturating_add(instances);
        }
    }
    None
}

/// Schedule the plan's output: the widening it needs, then one write per channel.
fn lower_output(
    ir: &GraphIr,
    profile: &HostProfile,
    validated: &Validated,
    warnings: &mut impl warning_storage::Collector,
    state: &mut Lowering,
    slots: &lookup::NodeBindings<BufferSlot>,
    id: NodeId,
) -> Result<(), storage::PreparationStorageError> {
    let Some(source) = ir
        .edges()
        .iter()
        .find(|edge| edge.to() == (id, PortId::FIRST))
        .and_then(|edge| {
            ir.routed_output(edge.from().0, edge.from().1, *slots.get(&edge.from().0)?)
        })
    else {
        return Ok(());
    };
    let layout = profile.capabilities().channel_layout();
    // The **validator's** record decides this, not the layout: validation is the one
    // authority on what an edge needs, and re-deriving it here would make lowering a
    // second one that could disagree.
    let widening = ir
        .edges()
        .iter()
        .find(|edge| edge.to().0 == id)
        .and_then(|edge| {
            validated
                .conversions()
                .iter()
                .find(|conversion| conversion.edge == edge.id())
        })
        .copied();

    // ADR-0041 clauses 2 and 8: a signal of `c` channels occupies **one** region of
    // `c * Q` samples, so a mono signal reaching a wider port is widened by one scheduled
    // operation that duplicates each sample into both channels of one wider region —
    // not, as ADR-0002 clause 2 had it, by one buffer and one operation per channel.
    let out = match widening {
        Some(widening) => {
            let copy = node::copy_descriptor();
            let prepared = state.prepare(node::prepare_copy())?;
            let (_, out) = state.schedule(
                &copy,
                prepared,
                crate::node::kernels::pair_inputs(Some(source), None),
                layout,
                NodeRole::Global,
            )?;
            state.record_inserted()?;
            // Clause 9's third requirement. The schedule and the buffer count carry the
            // conversion; without this a reader of the outcome would have to infer from
            // the operation list that the compiler widened their signal.
            warnings.record_warning(CompileWarning::ConversionInserted {
                edge: widening.edge,
                conversion: widening.conversion,
            });
            out
        }
        // The signal already has the stream's layout, so the boundary is a copy and the
        // schedule holds no conversion at all.
        None => source,
    };
    state.push_op(PlanOp::Output { source: out })?;
    Ok(())
}

#[cfg(test)]
mod sampler_map_tests;

mod sampler_selection;

#[cfg(test)]
mod sampler_bank_tests;

#[cfg(test)]
mod sampler_preparation_tests;

#[cfg(test)]
mod report_original;
#[cfg(test)]
mod report_tests;

#[cfg(test)]
pub(crate) mod resource_original;

/// Unit-only fixture for source populations not admitted by the public compiler.
/// Integration/application code cannot reach this helper.
#[cfg(test)]
pub(crate) fn lower_group_source_fixture(
    ir: &GraphIr,
    profile: &HostProfile,
) -> Result<CompiledPlan, CompileError> {
    let validated = validate(ir, profile.capabilities().channel_layout())?;
    let paths = crate::latency::analyze(
        ir,
        validated.order(),
        profile.capabilities().sample_rate(),
        ir.declarations().compensation,
    )?;
    let mut warnings = Vec::new();
    let mut sampler_preparation = crate::sample::preparation::NativeSamplerPreparation;
    let id = issue_plan_id().ok_or(CompileError::PlanIdentityExhausted)?;
    let lowered = lower(
        ir,
        profile,
        &validated,
        &mut warnings,
        ArenaPolicy::Reuse,
        &paths,
        PlanPreparation {
            id,
            sampler_maps: Vec::new(),
            sampler_preparation: &mut sampler_preparation,
        },
    )?;
    lowered
        .into_plan(profile, ir.declarations(), paths)
        .map_err(CompileError::from)
}
