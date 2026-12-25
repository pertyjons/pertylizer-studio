//! Native note-random v1. Hashes are draws, never logical identity.

use sha2::{Digest, Sha256};
use std::num::NonZeroU32;

use crate::{
    identity::{NodeId, PatternId, PersistentId, PlacementId, ProjectNamespace},
    note_grid::NoteRandomSeed,
    occurrence::{
        EmissionRole, EmissionStep, LocalNoteTick, LogicalNoteOccurrence, NoteHost, NoteOrigin,
    },
    sampling::UnitValue,
    values::ProjectSeed,
};

#[derive(Debug, Clone, Copy)]
#[must_use]
pub(crate) struct NoteRandomContext(ProjectSeed);

#[derive(Clone, Copy)]
pub(crate) struct ArpRandomKey {
    pub namespace: ProjectNamespace,
    pub placement: Option<PlacementId>,
    pub pattern: PatternId,
    pub host: NoteHost,
    pub node: NodeId,
    pub trigger: LocalNoteTick,
    pub anchor: LocalNoteTick,
}

#[derive(Clone, Copy)]
enum NoteRandomDomain {
    NoteProbability,
    GraphProbability,
    HumanizeVelocity,
    HumanizeDuration,
    ScriptEvent,
}

#[derive(Clone, Copy)]
pub(crate) enum NodeRandomDomain {
    GraphProbability,
    HumanizeVelocity,
    HumanizeDuration,
    ScriptEvent,
}
impl NoteRandomDomain {
    const fn tag(self) -> u8 {
        match self {
            Self::NoteProbability => 1,
            Self::GraphProbability => 2,
            Self::HumanizeVelocity => 3,
            Self::HumanizeDuration => 4,
            Self::ScriptEvent => 6,
        }
    }
}

#[must_use]
pub(crate) struct NoteRandomDraw([u8; 32]);
#[derive(Clone, Copy)]
#[must_use]
pub(crate) struct ScriptVmSeed(u64);
impl ScriptVmSeed {
    pub(crate) const fn get(self) -> u64 {
        self.0
    }
}

impl NoteRandomDraw {
    pub(crate) fn vm_seed(&self) -> ScriptVmSeed {
        let mut bytes = [0; 8];
        bytes.copy_from_slice(&self.0[..8]);
        ScriptVmSeed(u64::from_be_bytes(bytes))
    }

    pub(crate) fn unit(&self) -> f32 {
        // Exactly representable integer arithmetic up to 2^24 - 1, without a
        // precision-losing cast or a rounded-up endpoint of one.
        (f32::from(self.0[0]) * 65_536.0 + f32::from(self.0[1]) * 256.0 + f32::from(self.0[2]))
            / 16_777_216.0
    }
    pub(crate) fn bipolar(&self) -> f32 {
        self.unit() * 2.0 - 1.0
    }
    pub(crate) fn keeps(&self, probability: UnitValue) -> bool {
        self.unit() < probability.as_normalized().as_f32()
    }
    #[cfg(test)]
    pub(crate) const fn fingerprint(&self) -> [u8; 32] {
        self.0
    }
}

impl NoteRandomContext {
    pub(crate) fn arpeggiator_choice(self, key: ArpRandomKey, bound: NonZeroU32) -> u32 {
        let bytes = self.arpeggiator_draw(key);
        let mut prefix = [0; 8];
        prefix.copy_from_slice(&bytes[..8]);
        let choice = u64::from_be_bytes(prefix) % u64::from(bound.get());
        // Modulo a positive u32 bound is proven to fit u32.
        #[allow(clippy::cast_possible_truncation)]
        {
            choice as u32
        }
    }
    fn arpeggiator_draw(self, key: ArpRandomKey) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(b"pertylizer.note-random.v1\0");
        hash.update([5]); // Independent from probability and both Humanize draws.
        hash.update(self.0.as_u64().to_be_bytes());
        hash.update(key.namespace.as_bytes());
        optional_id(&mut hash, key.placement);
        id(&mut hash, key.pattern);
        host(&mut hash, key.host);
        id(&mut hash, key.node);
        hash.update(key.trigger.get().to_be_bytes());
        hash.update(key.anchor.get().to_be_bytes());
        hash.finalize().into()
    }
    pub(crate) const fn new(seed: ProjectSeed) -> Self {
        Self(seed)
    }
    pub(crate) fn note_probability(self, source: &LogicalNoteOccurrence) -> NoteRandomDraw {
        self.draw(NoteRandomDomain::NoteProbability, source, None)
    }
    pub(crate) fn node_draw(
        self,
        domain: NodeRandomDomain,
        source: &LogicalNoteOccurrence,
        host: NoteHost,
        node: NodeId,
        seed: NoteRandomSeed,
    ) -> NoteRandomDraw {
        let domain = match domain {
            NodeRandomDomain::GraphProbability => NoteRandomDomain::GraphProbability,
            NodeRandomDomain::HumanizeVelocity => NoteRandomDomain::HumanizeVelocity,
            NodeRandomDomain::HumanizeDuration => NoteRandomDomain::HumanizeDuration,
            NodeRandomDomain::ScriptEvent => NoteRandomDomain::ScriptEvent,
        };
        self.draw(domain, source, Some((host, node, seed)))
    }
    fn draw(
        self,
        domain: NoteRandomDomain,
        source: &LogicalNoteOccurrence,
        node: Option<(NoteHost, NodeId, NoteRandomSeed)>,
    ) -> NoteRandomDraw {
        let mut hash = Sha256::new();
        hash.update(b"pertylizer.note-random.v1\0");
        hash.update([domain.tag()]);
        hash.update(self.0.as_u64().to_be_bytes());
        hash.update(source.namespace().as_bytes());
        optional_id(&mut hash, source.placement());
        id(&mut hash, source.pattern());
        let passes = matches!(
            domain,
            NoteRandomDomain::NoteProbability | NoteRandomDomain::ScriptEvent
        );
        hash.update([u8::from(passes)]);
        if passes {
            hash.update(source.placement_pass().get().to_be_bytes());
            hash.update(source.transport_pass().get().to_be_bytes());
        }
        match source.origin() {
            NoteOrigin::Authored(note) => {
                hash.update([0]);
                id(&mut hash, note);
            }
            NoteOrigin::Generated {
                host: owner,
                node,
                trigger,
            } => {
                hash.update([1]);
                host(&mut hash, owner);
                id(&mut hash, node);
                hash.update(trigger.get().to_be_bytes());
            }
        }
        for step in source.path() {
            hash.update([1]); // Path item; zero below terminates the sequence.
            match *step {
                EmissionStep::Ornament { hit } => {
                    hash.update([0]);
                    hash.update(hit.get().to_be_bytes());
                }
                EmissionStep::Node {
                    host: owner,
                    node,
                    role,
                } => {
                    hash.update([1]);
                    host(&mut hash, owner);
                    id(&mut hash, node);
                    match role {
                        EmissionRole::ChordTone(index) => {
                            hash.update([0]);
                            hash.update(index.get().to_be_bytes());
                        }
                        EmissionRole::ArpeggiatorVoice { step_tick, voice } => {
                            hash.update([1]);
                            hash.update(step_tick.get().to_be_bytes());
                            hash.update(voice.get().to_be_bytes());
                        }
                        EmissionRole::DelayEcho(index) => {
                            hash.update([2]);
                            hash.update(index.get().to_be_bytes());
                        }
                        EmissionRole::RatchetHit(index) => {
                            hash.update([3]);
                            hash.update(index.get().to_be_bytes());
                        }
                    }
                }
            }
        }
        hash.update([0]);
        if let Some((owner, node, seed)) = node {
            hash.update([1]);
            host(&mut hash, owner);
            id(&mut hash, node);
            hash.update(seed.as_u64().to_be_bytes());
        } else {
            hash.update([0]);
        }
        NoteRandomDraw(hash.finalize().into())
    }
}

fn id<I: PersistentId>(hash: &mut Sha256, value: I) {
    hash.update(value.ordinal().as_u64().to_be_bytes());
}
fn optional_id<I: PersistentId>(hash: &mut Sha256, value: Option<I>) {
    // Persistent ordinals are NonZeroU64; 0 cleanly separates unplaced patterns
    // from every placed occurrence while preserving identical v1 hashes for Some.
    hash.update(value.map_or(0_u64, |v| v.ordinal().as_u64()).to_be_bytes());
}
fn host(hash: &mut Sha256, value: NoteHost) {
    match value {
        NoteHost::Pattern(pattern) => {
            hash.update([0]);
            id(hash, pattern);
        }
        NoteHost::Note(note) => {
            hash.update([1]);
            id(hash, note);
        }
    }
}

#[cfg(test)]
mod tests;
