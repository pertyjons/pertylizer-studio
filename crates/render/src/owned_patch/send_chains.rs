//! What the tracks of a shared instrument send.
//!
//! The effects of a shared instrument run on all its tracks together, so one track's sends
//! cannot be taken after them. Each track that sends therefore has its own trim and effects
//! beside the shared ones. They feed its sends and nothing else.
use super::*;
use perty_engine::ir::GraphIrBuilder;
use perty_project::{automation::TargetOwner, document::ProjectCandidate};

/// The tracks of the instrument that have their own way to their sends.
pub(super) fn tracks(
    data: &ProjectCandidate,
    instrument: InstrumentId,
) -> impl Iterator<Item = &InstrumentTrack> {
    let bound = move || {
        data.tracks.iter().filter_map(move |track| match track {
            Track::Instrument(track) if track.instrument == Some(instrument) => Some(track),
            _ => None,
        })
    };
    let shared = bound().nth(1).is_some();
    bound().filter(move |track| shared && !track.sends.is_empty())
}

/// How many extra places a change of the target reaches.
pub(super) fn copies(data: &ProjectCandidate, owner: &TargetOwner) -> usize {
    let instrument = match owner {
        TargetOwner::Instance(id) => Some(*id),
        TargetOwner::Node(id) => (data.instruments.iter())
            .find(|instance| (instance.channel.inserts.nodes.iter()).any(|node| node.id == *id))
            .map(|instance| instance.id),
        _ => None,
    };
    instrument.map_or(0, |id| tracks(data, id).count())
}

fn trim(ns: ProjectNamespace, track: &InstrumentTrack) -> Result<DerivedNodeIdentity> {
    let owner = checked(LogicalTrackIdentity::new(ns, track.id.as_u64()))?;
    checked(DerivedNodeIdentity::new(DerivedNodeRole::TrackSendTrim {
        owner,
    }))
}

fn insert(
    ns: ProjectNamespace,
    track: &InstrumentTrack,
    node: NodeId,
) -> Result<DerivedNodeIdentity> {
    let owner = checked(LogicalTrackIdentity::new(ns, track.id.as_u64()))?;
    let insert = checked(LogicalNodeIdentity::new(ns, node.as_u64()))?;
    checked(DerivedNodeIdentity::new(DerivedNodeRole::TrackSendInsert {
        owner,
        insert,
    }))
}

/// The trims beside the instrument's own.
pub(super) fn trims(
    snapshot: &ProjectSnapshot,
    derived: &BTreeMap<DerivedNodeIdentity, CoreNode>,
    instrument: InstrumentId,
) -> Result<Vec<CoreNode>> {
    let mut found = Vec::new();
    for track in tracks(snapshot.document().data(), instrument) {
        found.extend(derived.get(&trim(namespace(snapshot), track)?).copied());
    }
    Ok(found)
}

/// The copies of one of the instrument's effects.
pub(super) fn inserts(
    snapshot: &ProjectSnapshot,
    derived: &BTreeMap<DerivedNodeIdentity, CoreNode>,
    node: NodeId,
) -> Result<Vec<CoreNode>> {
    let mut found = Vec::new();
    for track in &snapshot.document().data().tracks {
        if let Track::Instrument(track) = track {
            found.extend((derived.get(&insert(namespace(snapshot), track, node)?)).copied());
        }
    }
    Ok(found)
}

/// Builds one track's way to its sends and returns where they tap it.
pub(super) fn emit(
    mut builder: GraphIrBuilder,
    snapshot: &ProjectSnapshot,
    (instance, track): (&InstrumentInstance, &InstrumentTrack),
    scope: ExecutionScope,
    next: &mut u32,
    derived: &mut BTreeMap<DerivedNodeIdentity, CoreNode>,
) -> Result<(GraphIrBuilder, CoreNode)> {
    let ns = namespace(snapshot);
    let owner = checked(LogicalTrackIdentity::new(ns, track.id.as_u64()))?;
    let mix = checked(DerivedNodeIdentity::new(
        DerivedNodeRole::TrackPerformanceMix { owner },
    ))?;
    let mut previous = *derived
        .get(&mix)
        .ok_or_else(|| unsupported(track.id, "track mix of a send"))?;
    let chain = effects::PreparedChain::prepare(
        &instance.channel.inserts,
        &instance.channel.insert_order,
        scope,
        ns,
    )?;
    let first = IrNodeKind::Trim {
        level: amplitude(instance.trim.as_gain().as_f32())?,
    };
    let mut stages = vec![(trim(ns, track)?, first, ExecutionScope::InstrumentInstance)];
    for (node, kind) in chain.kinds() {
        stages.push((insert(ns, track, node)?, kind, scope));
    }
    let mut address = || {
        let id = CoreNode::new(*next);
        *next = next
            .checked_add(1)
            .ok_or(Fault::Overflow("track send node address"))?;
        Ok::<_, Fault>(id)
    };
    for (identity, kind, scope) in stages {
        let id = address()?;
        builder = builder.derived_node(id, identity, kind, scope).connect(
            (previous, PortId::FIRST),
            (id, PortId::FIRST),
            SignalDomain::Audio,
        );
        if derived.insert(identity, id).is_some() {
            return Err(unsupported(track.id, "duplicate derived identity"));
        }
        previous = id;
    }
    // The engine wants a strip in every channel that sends. Nothing hears this one.
    let strip = address()?;
    let kind = IrNodeKind::Channel {
        fader: Amplitude::UNITY,
        pan: BipolarValue::ZERO,
        muted: true,
    };
    builder = builder.node(strip, kind, scope).connect(
        (previous, PortId::FIRST),
        (strip, PortId::FIRST),
        SignalDomain::Audio,
    );
    Ok((builder, previous))
}
