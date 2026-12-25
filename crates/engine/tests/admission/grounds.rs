//! The one rule that admits each field.
use super::*;

/// What admits a profile field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ground {
    /// A queried host capability, under ADR-0021 part 4 and ADR-0032 clause 12.
    QueriedCapability,
    /// Ground 1: a ledger entry owned `HostProfile`.
    LedgerOwned,
    /// Ground 2: a field an accepted ADR creates.
    AcceptedDecision,
    /// Ground 3: the enumerated residual set.
    Residual,
}

/// The admitting rule for every field, written out so the test can check the partition.
fn ground_of(field: ResourceField) -> Ground {
    use Ground::{AcceptedDecision, LedgerOwned, QueriedCapability, Residual};
    match field {
        // The closed capability set: three queried values.
        ResourceField::SampleRate
        | ResourceField::MaximumBlockSize
        | ResourceField::ChannelLayout => QueriedCapability,

        // Ground 2: ADR-0032 clause 21 creates the forward horizon, and ADR-0046
        // clause 1 creates the seven producer fields.
        ResourceField::ForwardEventHorizon
        | ResourceField::CompiledEventShare
        | ResourceField::AuthoredRuntimeEventShare
        | ResourceField::LiveEventShare
        | ResourceField::SessionEventShare
        | ResourceField::InternalEventShare
        | ResourceField::ReleaseEventShare
        | ResourceField::ReleaseHoldCapacity
        | ResourceField::MaxTrackedInputNotes
        | ResourceField::MaxCaptureSources
        | ResourceField::MaxCapturePasses
        | ResourceField::MaxPendingCaptureResults
        | ResourceField::MaxCaptureBytes
        | ResourceField::MaxAudioCaptureFrames
        | ResourceField::MaxProjectionTicks
        | ResourceField::CaptureLatenessAllowance
        | ResourceField::SamplerSelectionZones
        | ResourceField::SamplerSelectionWork
        | ResourceField::SamplerSelectionPreparedBytes
        | ResourceField::SamplerSelectionScratchBytes
        => AcceptedDecision,

        // Ground 3, the enumerated residual: the six no-antecedent fields other than the
        // horizon, plus the two whose ledger rows are provenance rather than a ground.
        ResourceField::MaxActiveVoices
        | ResourceField::MaxScheduledEventsInFlight
        | ResourceField::MaxMixChannels
        | ResourceField::MaxBuses
        | ResourceField::MaxConcurrentRetiringVoices
        | ResourceField::PredictedQuantumCostRatio
        | ResourceField::MaxHeldNotes
        | ResourceField::MaxEventsPerQuantum
        // Added to ground 3's closed list by this specification, as its own rule
        // requires: ADR-0046 establishes that live ingress uses fixed registered queues
        // but explicitly does not create their capacity fields.
        | ResourceField::PerformanceIngressCapacity => Residual,

        // Ground 1: everything else has a `HostProfile`-owned ledger entry.
        ResourceField::AcceptedSampleRates
        | ResourceField::MaxNodes
        | ResourceField::MaxEdges
        | ResourceField::MaxFanOutPerPort
        | ResourceField::MaxModGraphNodes
        | ResourceField::MaxNoteGraphNodes
        | ResourceField::VoicesPerInstrument
        | ResourceField::RetirementCrossfade
        | ResourceField::MaxNoteExpansionPerTick
        | ResourceField::CommandQueueCapacity
        | ResourceField::EventEgressCapacity
        | ResourceField::MaxObservationTaps
        | ResourceField::TelemetryRingFrames
        | ResourceField::AnalyzerFftSize
        | ResourceField::MaxSendsPerChannel
        | ResourceField::PreparedImmutableBytes
        | ResourceField::MutableStateBytes
        | ResourceField::BufferScratchBytes
        | ResourceField::MaxInstructionsPerProgram
        | ResourceField::MaxSourcesPerProgram
        | ResourceField::MaxStateSlotsPerProgram
        | ResourceField::MaxLocalsPerProgram
        | ResourceField::MaxEvalStackDepth
        | ResourceField::MaxArraysPerProgram
        | ResourceField::MaxArrayElements
        | ResourceField::MaxEmitsPerProgram
        | ResourceField::ModMatrixSlotsPerVoice
        | ResourceField::ScriptHostSlotsPerVoice
        | ResourceField::MaxHeldNotesPerTake
        | ResourceField::MaxRecordedEventsPerTake => LedgerOwned,
    }
}

#[test]
fn every_field_is_admitted_by_exactly_one_rule() {
    // `HOST-INV-005`. The match above is exhaustive, so a new field must be classified
    // rather than silently escaping the check, and `Ground` has one variant per rule, so
    // a field cannot match two.
    //
    // The capability half is asserted against the **closed set of three queried
    // values**. `source` is the fourth `HostCapabilities` member and is not a report
    // field: nothing queries it, so ADR-0021 part 4 could not admit it, and
    // `HOST-INV-003` admits it instead.
    let queried: Vec<_> = ResourceField::ALL
        .into_iter()
        .filter(|field| ground_of(*field) == Ground::QueriedCapability)
        .collect();
    assert_eq!(
        queried,
        vec![
            ResourceField::SampleRate,
            ResourceField::MaximumBlockSize,
            ResourceField::ChannelLayout
        ],
        "the queried-capability set is closed at three; adding one is a specification change"
    );

    // The residual is a closed list, not "everything else" — that would admit a
    // protocol- or job-owned capacity by default.
    let residual: Vec<_> = ResourceField::ALL
        .into_iter()
        .filter(|field| ground_of(*field) == Ground::Residual)
        .collect();
    // Asserted as a list rather than a count, because the count cannot say *which* field
    // was added and this list is closed by rule. Ground 3 grew by one when the
    // renderer-ingress store gained a capacity: ADR-0046 requires live ingress to use
    // fixed registered queues but explicitly does not create their capacity fields, so
    // the field takes the specification's own route of an explicit addition here.
    assert_eq!(
        residual,
        vec![
            ResourceField::MaxActiveVoices,
            ResourceField::MaxHeldNotes,
            ResourceField::MaxConcurrentRetiringVoices,
            ResourceField::MaxEventsPerQuantum,
            ResourceField::MaxScheduledEventsInFlight,
            ResourceField::MaxMixChannels,
            ResourceField::MaxBuses,
            ResourceField::PredictedQuantumCostRatio,
            ResourceField::PerformanceIngressCapacity,
        ],
        "the residual set is closed: the six no-antecedent fields, max_held_notes, \
         max_events_per_quantum, and the renderer-ingress capacity"
    );

    // Ground 2 is a closed list too. ADR-0024 adds eight capture settings; ADR-0032 clause 21
    // creates the horizon, and ADR-0046 clause 1 creates the six producer shares and the
    // release-hold capacity. A field added here without an accepted record behind it is
    // exactly what `HOST-INV-005` refuses, so the list is asserted rather than counted.
    let by_decision: Vec<_> = ResourceField::ALL
        .into_iter()
        .filter(|field| ground_of(*field) == Ground::AcceptedDecision)
        .collect();
    assert_eq!(
        by_decision,
        vec![
            ResourceField::ForwardEventHorizon,
            ResourceField::SamplerSelectionZones,
            ResourceField::SamplerSelectionWork,
            ResourceField::SamplerSelectionPreparedBytes,
            ResourceField::SamplerSelectionScratchBytes,
            ResourceField::CompiledEventShare,
            ResourceField::AuthoredRuntimeEventShare,
            ResourceField::LiveEventShare,
            ResourceField::SessionEventShare,
            ResourceField::InternalEventShare,
            ResourceField::ReleaseEventShare,
            ResourceField::ReleaseHoldCapacity,
            ResourceField::MaxTrackedInputNotes,
            ResourceField::MaxCaptureSources,
            ResourceField::MaxCapturePasses,
            ResourceField::MaxPendingCaptureResults,
            ResourceField::MaxCaptureBytes,
            ResourceField::MaxAudioCaptureFrames,
            ResourceField::MaxProjectionTicks,
            ResourceField::CaptureLatenessAllowance,
        ]
    );
}

#[test]
fn no_profile_field_carries_a_quantum() {
    // `HOST-INV-004`: the render quantum is not a profile field, is not derived from
    // one, and is not configurable. The mechanical half of the invariant is the
    // compile-time assertion in `time`; this is the other half — a field named for the
    // quantum would be one, and the two fields whose names mention it are a per-quantum
    // *count* and a per-quantum *ratio*, neither of which is the quantum.
    let named: Vec<_> = ResourceField::ALL
        .into_iter()
        .filter(|field| field.name().contains("quantum"))
        .collect();
    assert_eq!(
        named,
        vec![
            ResourceField::MaxEventsPerQuantum,
            ResourceField::PredictedQuantumCostRatio
        ],
        "a field carrying the quantum itself would appear here"
    );
}
