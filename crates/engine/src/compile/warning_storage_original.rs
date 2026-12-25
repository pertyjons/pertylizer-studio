//! Frozen parent c8b2a44a compiler, field scan and post-lowering warning algorithms.
//! Explicit old lowerer import, local Vec outcome and visibility/name adapters only.
use super::lookup_original::lower_original as lower;
use super::*;
#[derive(Debug, PartialEq)]
pub(super) struct CompileOutcome {
    pub(super) report: ResourceReport,
    pub(super) warnings: Vec<CompileWarning>,
    pub(super) plan: Result<CompiledPlan, CompileError>,
}
pub(super) fn compile_original(
    ir: &GraphIr,
    config: &RenderConfig,
    policy: ArenaPolicy,
    issue: impl FnOnce() -> Option<crate::plan::PlanId>,
    reservation: &mut impl SamplerBankReservation,
    sampler_preparation: &mut dyn crate::sample::preparation::SamplerPreparation,
) -> CompileOutcome {
    let profile = config.host_profile();
    let mut warnings = Vec::new();
    for program in ir.scripts() {
        if let Some(scope) = ir.scope_of(program.node())
            && let Some(estimate) = program.audio_cost(scope, profile, ir.scope_rate(scope))
            && estimate.per_quantum > estimate.warning_threshold
        {
            warnings.push(CompileWarning::AudioScriptWork { estimate });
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
            return CompileOutcome {
                report: preflight,
                warnings,
                plan: Err(error),
            };
        }
    };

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
        return CompileOutcome {
            report: preflight,
            warnings,
            plan: Err(CompileError::SamplerSelection {
                node,
                message: "FirstMatch trigger cannot be modulated or driven by an authored parameter source",
            }),
        };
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
            return CompileOutcome {
                report: preflight,
                warnings,
                plan: Err(error),
            };
        }
    };
    let report_paths = match paths.try_copy_for_report() {
        Ok(copy) => copy,
        Err(error) => {
            first_refusal(&preflight, &mut warnings, RefuseUpTo::Arena);
            return CompileOutcome {
                report: preflight,
                warnings,
                plan: Err(error.into()),
            };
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
        return CompileOutcome {
            report: preflight,
            warnings,
            plan: Err(error),
        };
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
            return CompileOutcome {
                report: preflight,
                warnings,
                plan: Err(CompileError::SamplerSelection {
                    node: node.id(),
                    message,
                }),
            };
        }
    }
    let Some(plan_id) = issue() else {
        warnings.extend_from_slice(validated.warnings());
        return CompileOutcome {
            report: preflight,
            warnings,
            plan: Err(CompileError::PlanIdentityExhausted),
        };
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
            return CompileOutcome {
                report: preflight,
                warnings,
                plan: Err(refusal),
            };
        }
    };
    let report_paths = match paths.try_copy_for_report() {
        Ok(copy) => copy,
        Err(error) => {
            warnings.retain(|warning| matches!(warning, CompileWarning::AudioScriptWork { .. }));
            warnings.extend_from_slice(validated.warnings());
            first_refusal(&preflight, &mut warnings, RefuseUpTo::Arena);
            return CompileOutcome {
                report: preflight,
                warnings,
                plan: Err(lowered.fault.unwrap_or_else(|| error.into())),
            };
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

    CompileOutcome {
        report,
        warnings,
        plan,
    }
}

fn first_refusal(
    report: &ResourceReport,
    warnings: &mut Vec<CompileWarning>,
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
                    warnings.push(CompileWarning::AdvisoryBudgetExceeded {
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

mod post_lowering {
    use super::*;
    use storage::{PreparationStage, StorageContext};
    pub(super) fn prepare(
        lowered: Lowered,
        ir: &GraphIr,
        profile: &HostProfile,
        paths: crate::latency::PathLatencies,
        warnings: &mut Vec<CompileWarning>,
    ) -> Result<CompiledPlan, CompileError> {
        let scheduled = storage::PreparationEntries::new(
            lowered
                .ops
                .iter()
                .filter(|op| matches!(op, PlanOp::Node(_)))
                .count(),
        );
        let _quote = storage::PostLoweringStorageQuote::for_graph(ir, scheduled)?;
        let storage = StorageContext::new(PreparationStage::Finalization);
        let mut plan = lowered.into_plan(profile, ir.declarations(), paths)?;
        let mut scripts = storage.reserve(ir.scripts().len(), "prepared Scripts")?;
        for program in ir.scripts() {
            let script = program.prepare(ir, &plan)?;
            storage.push(&mut scripts, script, "prepared Scripts")?;
        }
        plan.install_scripts(scripts);
        let programs =
            crate::producer_programs::ProducerPrograms::prepare(ir.declarations(), &plan)?;
        if !programs.internal.is_empty() {
            warnings.push(CompileWarning::InternalClearCostUnqualified {
                samples_per_quantum: programs.internal_clear_work,
            });
        }
        plan.producer_programs = programs;
        let predicted = ir
            .predicted_quantum_cost_ratio(profile.capabilities().sample_rate())
            .unwrap_or(profile.limits().cost().predicted_quantum_cost_ratio());
        plan.set_predicted_quantum_cost_ratio(predicted);
        Ok(plan)
    }
}
