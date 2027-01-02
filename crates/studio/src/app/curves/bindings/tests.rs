//! Module lanes of patterns, and the bindings of clips that are placed and moved.
use super::*;
use crate::{app::arrangement, song::Song};
use perty_core::units::DeviceSampleRate;
use perty_project::{
    authoring::operations::HistoryDirection,
    automation::{AutomationCurve, SongTick},
    sampling::UnitValue,
};
use perty_render::owned_patch::jobs::inspect_arrangement;

type Checked<T = ()> = Result<T, Error>;

struct Lab {
    song: Song,
    pattern: PatternId,
    /// Tracks that play an instrument each.
    tracks: [TrackId; 2],
}

fn plays(song: &Song) -> Option<String> {
    let snapshot = song.core.snapshot();
    inspect_arrangement(&snapshot, DeviceSampleRate::DVD_QUALITY)
        .unwrap_or_else(|error| Some(error.to_string()))
}

impl Lab {
    fn new() -> Checked<Self> {
        let song = arrangement::lab()?;
        let snapshot = song.core.snapshot();
        let data = snapshot.document().data();
        let mut lab = Self {
            pattern: data.patterns.first().ok_or("pattern")?.id,
            tracks: [
                data.tracks.first().ok_or("track")?.id(),
                data.tracks.get(1).ok_or("track")?.id(),
            ],
            song,
        };
        let _ = lab.place(0, 0)?;
        Ok(lab)
    }
    fn place(&mut self, track: usize, bar: u64) -> Checked<PlacementId> {
        arrangement::place_link(
            &mut self.song,
            self.tracks[track],
            SongTick::new(bar * BAR.as_u64()),
            self.pattern,
        )
    }
    fn data(&self) -> ProjectCandidate {
        self.song.core.snapshot().document().candidate()
    }
    fn source(&self) -> Checked<Pattern> {
        Ok(pattern(&self.data(), self.pattern)?.clone())
    }
    fn clip(&self, id: PlacementId) -> Checked<PatternPlacement> {
        let data = self.data();
        let clip = clips(&data, self.pattern).find(|clip| clip.id == id);
        Ok(clip.ok_or("clip")?.clone())
    }
    fn filter(&self, track: usize) -> Checked<NodeId> {
        use perty_project::graph::NodeDefinition;
        let data = self.data();
        let instrument = instrument(&data, self.tracks[track]).ok_or("instrument")?;
        let nodes = &instrument.patch.graph.nodes;
        (nodes
            .iter()
            .find(|node| matches!(node.definition, NodeDefinition::Filter(_))))
        .map(|node| node.id)
        .ok_or_else(|| "filter".into())
    }
    /// Adds a lane with a point for a parameter of the first track's filter.
    fn lane(&mut self, key: &str) -> Checked<AutomationLaneId> {
        let owner = Owner::Pattern(self.pattern);
        let snapshot = self.song.core.snapshot();
        let sections = targets::sections(&snapshot, owner)?;
        let name = format!("node-{}", self.filter(0)?.as_u64());
        let section = sections.iter().find(|section| section.key == name);
        let choices = &section.ok_or("section")?.choices;
        let choice = choices.iter().find(|choice| choice.key.contains(key));
        let target = choice.ok_or("choice")?.target.clone();
        let point = Knot {
            at: TickSpan::new(0),
            value: UnitValue::MAX,
            curve: AutomationCurve::Linear,
        };
        let data = snapshot.document().data();
        self.song
            .apply(owner.create_with(data, target, &[point])?)?;
        Ok(self.source()?.automation.last().ok_or("lane")?.id)
    }
    fn bound(&self, id: PlacementId) -> Checked<Option<NodeId>> {
        Ok(self.clip(id)?.node_bindings.first().ok_or("binding")?.node)
    }
    fn missing(&self, id: PlacementId) -> String {
        missing(&self.song.core.snapshot(), |clip| clip.id == id)
    }
    fn relocate(&mut self, id: PlacementId, track: usize) -> Checked {
        let mut clip = self.clip(id)?;
        clip.track = self.tracks[track];
        let ops = arrangement::relocated(&self.data(), &clip);
        self.song.apply_all(AtomicEdit::new(ops))
    }
}

/// The first lane makes a slot, the next one for the module uses it, and the last one to
/// go takes it along.
#[test]
fn a_module_has_one_slot_as_long_as_it_has_lanes() -> Checked {
    let mut lab = Lab::new()?;
    let before = lab.data();
    let cutoff = lab.lane("cutoff")?;
    assert_eq!(plays(&lab.song), None);
    let resonance = lab.lane("resonance")?;
    let source = lab.source()?;
    assert_eq!((source.node_slots.len(), source.automation.len()), (1, 2));
    assert!(source.node_slots[0].name.starts_with("Filter"));

    let owner = Owner::Pattern(lab.pattern);
    let sections = targets::sections(&lab.song.core.snapshot(), owner)?;
    let lanes = owner.lanes(&lab.data()).ok_or("lanes")?;
    for lane in &lanes {
        let (_, choice) = targets::find(&sections, &lane.target).ok_or("offered")?;
        assert_eq!(choice.refusal, None);
        let name = targets::name(&lab.song.core.snapshot(), owner, &sections, &lane.target);
        assert!(name.ends_with(&choice.label), "{name}");
    }

    let ops = owner.remove(&lab.data(), cutoff);
    lab.song.apply_all(AtomicEdit::new(ops))?;
    assert_eq!(lab.source()?.node_slots.len(), 1);
    let ops = owner.remove(&lab.data(), resonance);
    lab.song.apply_all(AtomicEdit::new(ops))?;
    assert_eq!(lab.source()?, *pattern(&before, lab.pattern)?);
    let revision = lab.song.core.snapshot().revision().expected();
    lab.song
        .core
        .change_history(revision, HistoryDirection::Undo)?;
    assert_eq!(lab.source()?.node_slots.len(), 1);
    assert_eq!(plays(&lab.song), None);
    Ok(())
}

/// A clip on the same instrument follows the others. On another one it waits for a choice.
#[test]
fn a_new_clip_binds_what_the_others_agree_on() -> Checked {
    let mut lab = Lab::new()?;
    let _ = lab.lane("cutoff")?;
    let same = lab.place(0, 1)?;
    assert_eq!(lab.bound(same)?, Some(lab.filter(0)?));
    assert_eq!(plays(&lab.song), None);

    let other = lab.place(1, 1)?;
    assert_eq!(lab.bound(other)?, None);
    let line = lab.missing(other);
    assert!(
        line.contains(&format!("Placement {}", other.as_u64())),
        "{line}"
    );
    assert!(plays(&lab.song).is_some());

    let source = lab.source()?;
    let slot = source.node_slots[0].id;
    let data = lab.data();
    let sine = instrument(&data, lab.tracks[1]).ok_or("sine")?;
    let offered = modules(&source, slot, sine)?;
    let filter = lab.filter(1)?;
    assert_eq!(
        offered.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        [filter]
    );
    lab.song.apply(bind(other, slot, Some(filter)))?;
    assert_eq!(
        (lab.missing(other), plays(&lab.song)),
        (String::new(), None)
    );
    let next = lab.place(1, 2)?;
    assert_eq!(lab.bound(next)?, Some(filter));

    // A clip that is left open does not speak against the others.
    lab.song.apply(bind(next, slot, None))?;
    assert_eq!(
        placed(&lab.data(), lab.pattern, lab.tracks[1], None)?[0].node,
        Some(filter)
    );
    Ok(())
}

#[test]
fn a_moved_clip_takes_known_modules_and_keeps_what_it_cannot_replace() -> Checked {
    let mut lab = Lab::new()?;
    let _ = lab.lane("cutoff")?;
    let moving = lab.place(0, 1)?;
    let (saw, sine) = (lab.filter(0)?, lab.filter(1)?);
    lab.relocate(moving, 1)?;
    assert_eq!(lab.bound(moving)?, Some(saw));
    assert!(!lab.missing(moving).is_empty());
    assert!(plays(&lab.song).is_some());
    lab.relocate(moving, 0)?;
    assert_eq!(
        (lab.missing(moving), plays(&lab.song)),
        (String::new(), None)
    );

    let there = lab.place(1, 0)?;
    let slot = lab.source()?.node_slots[0].id;
    lab.song.apply(bind(there, slot, Some(sine)))?;
    lab.relocate(moving, 1)?;
    assert_eq!(lab.bound(moving)?, Some(sine));
    assert_eq!(plays(&lab.song), None);

    // The track gets the other instrument, and its clips follow.
    let first = clips(&lab.data(), lab.pattern).next().ok_or("clip")?.id;
    let target = instrument(&lab.data(), lab.tracks[1]).ok_or("sine")?.id;
    let ops = instrumented(&lab.song.core.snapshot(), lab.tracks[0], Some(target));
    lab.song.apply_all(AtomicEdit::new(ops))?;
    assert_eq!(lab.bound(first)?, Some(sine));
    assert_eq!(plays(&lab.song), None);
    Ok(())
}

/// A second instrument is offered beside the first, and says that clips need a module.
#[test]
fn every_instrument_that_plays_the_pattern_has_its_modules() -> Checked {
    let mut lab = Lab::new()?;
    let _ = lab.place(1, 0)?;
    let owner = Owner::Pattern(lab.pattern);
    let sections = targets::sections(&lab.song.core.snapshot(), owner)?;
    for track in [0, 1] {
        let key = format!("node-{}", lab.filter(track)?.as_u64());
        let section = (sections.iter().find(|entry| entry.key == key)).ok_or("section")?;
        let name = &instrument(&lab.data(), lab.tracks[track])
            .ok_or("name")?
            .name
            .clone();
        assert!(section.label.ends_with(name.as_str()), "{}", section.label);
        let refusals: Vec<_> = section
            .choices
            .iter()
            .map(|choice| choice.refusal)
            .collect();
        assert!(!refusals.is_empty());
        assert!(
            refusals
                .iter()
                .all(|r| *r == Some(targets::Refusal::Unbound))
        );
    }
    Ok(())
}

/// An ordinary edit leaves the choice alone, whatever the other clips have.
#[test]
fn a_clip_that_stays_on_its_instrument_keeps_its_choice() -> Checked {
    let mut lab = Lab::new()?;
    let _ = lab.lane("cutoff")?;
    let open = lab.place(0, 1)?;
    let slot = lab.source()?.node_slots[0].id;
    lab.song.apply(bind(open, slot, None))?;
    lab.relocate(open, 0)?;
    assert_eq!(lab.bound(open)?, None);
    let same = instrument(&lab.data(), lab.tracks[0]).ok_or("saw")?.id;
    let ops = instrumented(&lab.song.core.snapshot(), lab.tracks[0], Some(same));
    lab.song.apply_all(AtomicEdit::new(ops))?;
    assert_eq!(lab.bound(open)?, None);

    // Slots that no longer serve make way for new ones, with names of their own.
    let first = clips(&lab.data(), lab.pattern).next().ok_or("clip")?.id;
    lab.song.apply(bind(first, slot, None))?;
    for _ in 0..3 {
        let _ = lab.lane("cutoff")?;
        let newest = lab.source()?.node_slots.last().ok_or("slot")?.id;
        lab.song.apply(bind(first, newest, None))?;
    }
    let names: BTreeSet<_> = (lab.source()?.node_slots.into_iter())
        .map(|slot| slot.name)
        .collect();
    assert_eq!(names.len(), 4, "{names:?}");
    Ok(())
}

/// Effects are numbered in the order that they play, and a delay's tone has two names.
#[test]
fn a_clip_is_offered_effects_by_the_names_of_the_chain() -> Checked {
    let mut lab = Lab::new()?;
    let data = lab.data();
    let channel = &instrument(&data, lab.tracks[0]).ok_or("saw")?.channel;
    let graph = channel.inserts.id;
    for _ in 0..2 {
        let draft = perty_project::authoring::operations::NodeDraft {
            description: String::new(),
            factory: crate::app::patch::canvas::creation::factory("delay", None)?,
        };
        let graph = perty_project::authoring::operations::GraphTarget::Existing(graph);
        lab.song.apply(Op::AddNode { graph, draft })?;
    }
    let data = lab.data();
    let order: Vec<_> = instrument(&data, lab.tracks[0])
        .ok_or("saw")?
        .channel
        .inserts
        .nodes()
        .map(|node| node.id)
        .collect();
    let turned: Vec<_> = order.iter().rev().copied().collect();
    lab.song.apply(Op::Graph(
        perty_project::authoring::operations::GraphEdit::SetEffectOrder {
            graph,
            order: turned.clone(),
        },
    ))?;
    let owner = Owner::Pattern(lab.pattern);
    let snapshot = lab.song.core.snapshot();
    let section = (targets::sections(&snapshot, owner)?.into_iter())
        .find(|section| section.key == format!("node-{}", turned[0].as_u64()))
        .ok_or("delay")?;
    let high_cut = perty_project::values::ParameterKey::try_from("high_cut".to_owned())?;
    let target = Target::Module(lane::NewSlot {
        name: section.label.clone(),
        node: turned[0],
        instrument: instrument(snapshot.document().data(), lab.tracks[0])
            .ok_or("saw")?
            .id,
        parameter: high_cut.into(),
    });
    lab.song
        .apply(owner.create(snapshot.document().data(), target)?)?;
    let source = lab.source()?;
    let data = lab.data();
    let saw = instrument(&data, lab.tracks[0]).ok_or("saw")?;
    let offered = modules(&source, source.node_slots[0].id, saw)?;
    assert_eq!(offered.len(), 2);
    assert!(offered.contains(&(turned[0], section.label.clone())));
    // The parameter is offered as the lane has it, so that it is known to have one.
    let lanes = owner.lanes(&data).ok_or("lanes")?;
    let sections = targets::sections(&lab.song.core.snapshot(), owner)?;
    let (again, _) = targets::find(&sections, &lanes[0].target).ok_or("offered")?;
    assert_eq!(again.key, section.key);
    Ok(())
}

/// A slot is only used again for what all its modules have, whichever instrument plays.
#[test]
fn a_slot_is_not_shared_with_a_module_that_lacks_the_parameter() -> Checked {
    use perty_project::graph::NodeDefinition;
    let mut lab = Lab::new()?;
    let _ = lab.lane("cutoff")?;
    let other = lab.place(1, 0)?;
    let slot = lab.source()?.node_slots[0].id;
    let data = lab.data();
    let sine = instrument(&data, lab.tracks[1]).ok_or("sine")?;
    let wrong = (sine.patch.graph.nodes.iter())
        .find(|node| !matches!(node.definition, NodeDefinition::Filter(_)))
        .ok_or("module")?;
    let target = |lab: &Lab| -> Checked<Target> {
        let owner = Owner::Pattern(lab.pattern);
        let sections = targets::sections(&lab.song.core.snapshot(), owner)?;
        let key = format!("node-{}", lab.filter(0)?.as_u64());
        let section = (sections.into_iter()).find(|section| section.key == key);
        let choice = (section.ok_or("section")?.choices.into_iter())
            .find(|choice| choice.key.contains("resonance"));
        Ok(choice.ok_or("choice")?.target)
    };
    assert!(matches!(target(&lab)?, Target::Pattern(_)));
    // The module has no cutoff, which Core lets pass and the renderer does not.
    lab.song.apply(bind(other, slot, Some(wrong.id)))?;
    assert!(lab.missing(other).contains("has no module"));
    assert!(plays(&lab.song).is_some());
    assert!(matches!(target(&lab)?, Target::Module(_)));
    // The lane of a later clip still plays.
    let _ = lab.place(0, 2)?;
    assert!(plays(&lab.song).is_some_and(|line| line.contains("automation lane")));
    Ok(())
}

/// A clip that moved to another instrument still names the old one's module. Nothing
/// sounds through that, so it does not keep the instrument in the project.
#[test]
fn an_old_module_binding_goes_with_its_instrument() -> Checked {
    let mut lab = Lab::new()?;
    let _lane = lab.lane("cutoff")?;
    let placed = lab.data().placements[0].id();
    let old = instrument(&lab.data(), lab.tracks[0]).ok_or("saw")?.id;
    lab.relocate(placed, 1)?;
    assert_eq!(lab.bound(placed)?, Some(lab.filter(0)?));
    let before = plays(&lab.song);
    let ops = crate::app::removal::track(&lab.song.core.snapshot(), lab.tracks[0])
        .map_err(|told| told.to_string())?;
    lab.song.apply_all(AtomicEdit::new(ops))?;
    let ops = crate::app::removal::instrument(&lab.song.core.snapshot(), old)
        .map_err(|told| told.to_string())?;
    lab.song.apply_all(AtomicEdit::new(ops))?;
    assert!(lab.data().instruments.iter().all(|entry| entry.id != old));
    assert_eq!(lab.bound(placed)?, None);
    assert_eq!(plays(&lab.song).is_some(), before.is_some());
    Ok(())
}

/// Points for a switch stay apart from others while no clip binds the module.
#[test]
fn an_unbound_switch_is_still_a_switch() -> Checked {
    use perty_project::authoring::operations::{GraphTarget, NodeDraft};
    let mut lab = Lab::new()?;
    let data = lab.data();
    let channel = &instrument(&data, lab.tracks[0]).ok_or("saw")?.channel;
    let graph = GraphTarget::Existing(channel.inserts.id);
    let draft = NodeDraft {
        description: String::new(),
        factory: crate::app::patch::canvas::creation::factory("spectral_blur", None)?,
    };
    lab.song.apply(Op::AddNode { graph, draft })?;
    let owner = Owner::Pattern(lab.pattern);
    let snapshot = lab.song.core.snapshot();
    let choice = (targets::sections(&snapshot, owner)?.into_iter())
        .flat_map(|section| section.choices)
        .find(|choice| choice.key.contains("freeze"))
        .ok_or("freeze")?;
    assert!(choice.scale.stepped());
    lab.song
        .apply(owner.create(snapshot.document().data(), choice.target)?)?;
    let slot = lab.source()?.node_slots[0].id;
    let clip = clips(&lab.data(), lab.pattern).next().ok_or("clip")?.id;
    lab.song.apply(bind(clip, slot, None))?;
    let snapshot = lab.song.core.snapshot();
    let lanes = owner.lanes(snapshot.document().data()).ok_or("lanes")?;
    let sections = targets::sections(&snapshot, owner)?;
    assert!(targets::scale(&snapshot, owner, &sections, &lanes[0])?.stepped());
    let name = targets::name(&snapshot, owner, &sections, &lanes[0].target);
    assert!(name.ends_with(&choice.label), "{name}");
    Ok(())
}
