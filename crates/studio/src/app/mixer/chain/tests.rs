use super::*;
use crate::{app::mixer::returns, song::Song};
use perty_core::units::{DeviceSampleRate, Gain, Semitones};
use perty_project::authoring::operations::EditorEdit;
use perty_project::{
    authoring::{
        operations::{AtomicEdit, ClipSource, HistoryDirection, PlaceClip, TrackTarget},
        parameter_fields::FieldChange,
    },
    automation::SongTick,
    document::{AudioTap, AudioTapOwner, TapPosition},
    timeline::LoopMode,
    values::{LinearGain, Transpose},
};
use perty_render::owned_patch::jobs::{ArrangementPreview, PreparedArrangementProgram};

const RATE: DeviceSampleRate = DeviceSampleRate::DVD_QUALITY;

/// A song with a clip on both tracks, which both send to one return.
fn song(effect: Option<(&str, &str)>) -> Result<(Song, ChainId), Error> {
    let mut song = crate::app::arrangement_lab()?;
    song.apply(returns::draft(&song.core.snapshot(), effect)?)?;
    let s = song.core.snapshot();
    let bus = s.document().data().returns[0].id;
    for strip in crate::app::mixer::strips::all(&s) {
        if strip != crate::app::mixer::strips::StripId::Return(bus) {
            song.apply(
                strip.set_sends(vec![perty_project::document::TrackSendBinding {
                    target: bus,
                    level: perty_project::sampling::UnitValue::MAX,
                    pre_fader: false,
                    enabled: true,
                }]),
            )?;
        }
    }
    let data = s.document().data();
    let pattern = data.patterns[0].id;
    for track in &data.tracks {
        song.apply(Op::PlaceClip(PlaceClip {
            source: ClipSource::Pattern {
                pattern,
                transpose: Transpose::try_from(Semitones::ZERO)?,
                gain: LinearGain::try_from(Gain::UNITY)?,
            },
            track: TrackTarget::Existing(track.id()),
            start: SongTick::new(0),
            length_override: None,
            loop_mode: LoopMode::Clip,
            node_bindings: Vec::new(),
        }))?;
    }
    Ok((song, ChainId::Return(bus)))
}

fn edit<E: std::fmt::Display>(
    song: &mut Song,
    chain: ChainId,
    make: impl FnOnce(&Chain<'_>) -> Result<Vec<Op>, E>,
) -> Result<(), Error> {
    let s = song.core.snapshot();
    let ops = make(&chain.read(&s)?).map_err(|told| told.to_string())?;
    song.apply_all(AtomicEdit::new(ops))
}

fn kinds(song: &Song, chain: ChainId) -> Result<Vec<(NodeId, String)>, Error> {
    let s = song.core.snapshot();
    chain
        .read(&s)?
        .effects()
        .iter()
        .map(|effect| {
            let module =
                perty_project::authoring::presentation::module_type(&effect.node.definition)?;
            Ok((effect.node.id, module.ok_or("type")?.variant.to_owned()))
        })
        .collect()
}

fn step(song: &mut Song, direction: HistoryDirection) -> Result<(), Error> {
    let revision = song.core.snapshot().revision().expected();
    song.core.change_history(revision, direction)
}

/// The authored content without the allocation, which never goes back.
fn content(song: &Song) -> ProjectCandidate {
    let mut data = song.core.snapshot().document().candidate();
    data.allocation = crate::app::arrangement_lab()
        .map(|lab| lab.core.snapshot().document().data().allocation.clone())
        .unwrap_or(data.allocation);
    data
}

/// The mix of an effect that the register gives one.
fn mix(song: &Song, node: NodeId, kind: &str) -> Result<Option<f64>, Error> {
    if perty_project::authoring::parameter_domains::field(kind, "/mix").is_none() {
        return Ok(None);
    }
    let field = song.read_field(node, "/mix")?;
    Ok(Some(field["native_value"].as_f64().ok_or("number")?))
}

#[test]
fn a_chain_edit_is_one_step_and_history_keeps_the_effects_identity() -> Result<(), Error> {
    let (mut song, chain) = song(Some(("reverb", "Reverb")))?;
    let start = content(&song);
    let depth = song.core.history_position()?.get();
    let reverb = kinds(&song, chain)?[0].0;

    edit(&mut song, chain, |c| c.add("delay"))?;
    let delay = kinds(&song, chain)?[1].0;
    edit(&mut song, chain, |c| c.shift(delay, Direction::Up))?;
    assert_eq!(
        kinds(&song, chain)?,
        [(delay, "delay".into()), (reverb, "reverb".into())]
    );
    song.apply(Op::SetParameterField {
        node: delay,
        change: FieldChange::new("/feedback", "0.25")?,
    })?;
    edit(&mut song, chain, |c| c.remove(reverb))?;
    assert_eq!(kinds(&song, chain)?, [(delay, "delay".into())]);
    assert_eq!(song.core.history_position()?.get(), depth + 4);

    let end = content(&song);
    let floor = song.core.snapshot().document().data().allocation.clone();
    for _ in 0..4 {
        step(&mut song, HistoryDirection::Undo)?;
    }
    assert_eq!(content(&song), start);
    assert_eq!(song.core.snapshot().document().data().allocation, floor);
    for _ in 0..4 {
        step(&mut song, HistoryDirection::Redo)?;
    }
    assert_eq!(content(&song), end);
    Ok(())
}

#[test]
fn the_ends_of_a_chain_do_not_move() -> Result<(), Error> {
    let (mut song, chain) = song(Some(("reverb", "Reverb")))?;
    edit(&mut song, chain, |c| c.add("delay"))?;
    let nodes = kinds(&song, chain)?;
    let s = song.core.snapshot();
    let read = chain.read(&s)?;
    assert!(read.shift(nodes[0].0, Direction::Up)?.is_empty());
    assert!(read.shift(nodes[1].0, Direction::Down)?.is_empty());
    assert!(read.add("oscillator").is_err());
    assert!(read.add("level_meter").is_err());
    Ok(())
}

fn render(song: &Song) -> Result<Vec<[f32; 2]>, Error> {
    Ok(
        ArrangementPreview::prepare(&song.core.snapshot(), RATE, || false)?
            .ok_or("cancelled")?
            .stereo()
            .to_vec(),
    )
}

#[test]
fn the_order_of_the_effects_is_heard() -> Result<(), Error> {
    let (mut song, chain) = song(Some(("distortion", "Distortion")))?;
    edit(&mut song, chain, |c| c.add("reverb"))?;
    let reverb = kinds(&song, chain)?[1].0;
    let first = render(&song)?;
    edit(&mut song, chain, |c| c.shift(reverb, Direction::Up))?;
    assert!(render(&song)? != first);
    edit(&mut song, chain, |c| c.shift(reverb, Direction::Down))?;
    assert!(render(&song)? == first);
    Ok(())
}

/// Adds every effect in turn after `before` and compiles the song.
fn every_effect(
    pick: impl Fn(&Song, ChainId) -> ChainId,
    before: Option<&str>,
    wet: bool,
) -> Result<(), Error> {
    let mut refused = Vec::new();
    for module in catalogue() {
        let (mut song, bus) = song(None)?;
        let chain = pick(&song, bus);
        if let Some(kind) = before {
            edit(&mut song, chain, |c| c.add(kind))?;
        }
        edit(&mut song, chain, |c| c.add(module.variant))?;
        let added = kinds(&song, chain)?.pop().ok_or("effect")?;
        assert_eq!(added.1, module.variant);
        let expected = if wet {
            Some(1.)
        } else {
            perty_project::authoring::parameter_domains::field(module.variant, "/mix")
                .and_then(|field| field.default_at(0))
                .map(str::parse)
                .transpose()?
        };
        let shown = mix(&song, added.0, module.variant)?;
        let same = match (shown, expected) {
            (Some(shown), Some(expected)) => (shown - expected).abs() < 1e-6,
            (None, _) => true,
            (Some(_), None) => false,
        };
        assert!(same, "{}: mix {shown:?}, not {expected:?}", module.variant);
        if let Err(error) = PreparedArrangementProgram::compile(&song.core.snapshot(), RATE) {
            refused.push(format!("{}: {error}", module.variant));
        }
    }
    assert!(refused.is_empty(), "{refused:#?}");
    Ok(())
}

#[test]
fn every_effect_starts_a_return() -> Result<(), Error> {
    every_effect(|_, bus| bus, None, true)
}

#[test]
fn every_effect_follows_another_on_a_return() -> Result<(), Error> {
    every_effect(|_, bus| bus, Some("tilt_eq"), false)
}

#[test]
fn every_effect_plays_on_the_master() -> Result<(), Error> {
    let master = |song: &Song, _| ChainId::Master(song.core.snapshot().document().data().master.id);
    every_effect(master, None, false)
}

#[test]
fn every_effect_plays_on_a_channel() -> Result<(), Error> {
    let channel =
        |song: &Song, _| ChainId::Channel(song.core.snapshot().document().data().instruments[0].id);
    every_effect(channel, None, false)
}

#[test]
fn a_sidechain_after_the_effects_does_not_hold_them() -> Result<(), Error> {
    use perty_project::document::DetectorSource;
    let (mut song, chain) = song(Some(("reverb", "Reverb")))?;
    let ChainId::Return(bus) = chain else {
        return Err("return".into());
    };
    let instrument = song.core.snapshot().document().data().instruments[0].id;
    edit(&mut song, ChainId::Channel(instrument), |c| {
        c.add("compressor")
    })?;
    let comp = song.core.snapshot().document().data().instruments[0]
        .channel
        .inserts
        .effects
        .last()
        .ok_or("comp")?
        .node
        .id;
    let source = DetectorSource::External(AudioTap {
        owner: AudioTapOwner::Bus(bus),
        position: TapPosition::PostEffects,
    });
    let revision = song.core.snapshot().revision().expected();
    song.write_field_json(
        revision,
        comp,
        "/detector_source",
        &serde_json::to_string(&source)?,
    )?;
    let reverb = kinds(&song, chain)?[0].0;
    edit(&mut song, chain, |c| c.remove(reverb))?;
    assert!(kinds(&song, chain)?.is_empty());
    let _plays = PreparedArrangementProgram::compile(&song.core.snapshot(), RATE)?;
    Ok(())
}

#[test]
fn removing_an_insert_forgets_its_place_on_the_canvas() -> Result<(), Error> {
    use perty_project::authoring::operations::NodeTarget;
    let (mut song, _) = song(None)?;
    let s = song.core.snapshot();
    let instrument = &s.document().data().instruments[0];
    let chain = ChainId::Channel(instrument.id);
    let graph = instrument.channel.inserts.id;
    edit(&mut song, chain, |c| c.add("delay"))?;
    let delay = kinds(&song, chain)?.pop().ok_or("delay")?.0;
    song.apply(Op::Editor(EditorEdit::SetNodePosition {
        graph: GraphTarget::Existing(graph),
        node: NodeTarget::Existing(delay),
        position: serde_json::from_value(serde_json::json!({"x": 10.0, "y": 20.0}))?,
    }))?;
    let placed = |song: &Song| {
        (song.core.snapshot().document().data().editor.layouts.iter())
            .any(|layout| layout.nodes.iter().any(|node| node.node == delay))
    };
    assert!(placed(&song));
    edit(&mut song, chain, |c| c.remove(delay))?;
    assert!(!placed(&song));
    Ok(())
}

#[test]
fn an_automated_effect_stays_and_says_why() -> Result<(), Error> {
    use perty_project::{
        authoring::operations::{AutomationEdit, AutomationLaneDraft},
        automation::{AbsoluteTarget, AutomationCurve, AutomationPoint, TargetOwner},
        sampling::UnitValue,
        values::ParameterKey,
    };
    let (mut song, chain) = song(Some(("reverb", "Reverb")))?;
    let reverb = kinds(&song, chain)?[0].0;
    song.apply(Op::Automation(AutomationEdit::Create(
        AutomationLaneDraft::Project {
            target: AbsoluteTarget {
                owner: TargetOwner::Node(reverb),
                parameter: ParameterKey::try_from("mix".to_owned())?.into(),
            },
            points: vec![AutomationPoint {
                at: SongTick::new(0),
                value: UnitValue::MAX,
                curve: AutomationCurve::Linear,
            }],
        },
    )))?;
    let before = song.core.snapshot();
    let error = edit(&mut song, chain, |c| c.remove(reverb))
        .err()
        .ok_or("removed")?;
    assert!(
        (error.to_string()).starts_with("This module is used by automation of the whole song"),
        "{error}"
    );
    assert_eq!(
        song.core.snapshot().document().data(),
        before.document().data()
    );
    Ok(())
}

/// The page of a chain says so, because Studio can open such a project.
#[test]
fn a_script_among_the_effects_does_not_play() -> Result<(), Error> {
    let (mut song, chain) = song(None)?;
    let s = song.core.snapshot();
    let graph = chain.read(&s)?.chain.id;
    let script = Op::AddNode {
        graph: GraphTarget::Existing(graph),
        draft: NodeDraft {
            description: String::new(),
            factory: factory("script", None)?,
        },
    };
    // Whether it is refused here or by the renderer, it never plays.
    if song.apply(script).is_ok() {
        assert!(PreparedArrangementProgram::compile(&song.core.snapshot(), RATE).is_err());
    }
    Ok(())
}

#[test]
fn bypassing_an_effect_is_undoable_and_renders_dry() -> Result<(), Error> {
    let (mut song, chain) = song(Some(("distortion", "Distortion")))?;
    let dist = kinds(&song, chain)?[0].0;
    let wet = render(&song)?;
    edit(&mut song, chain, |c| c.toggle_bypass(dist))?;
    assert!(chain.read(&song.core.snapshot())?.effects()[0].bypassed);
    let bypassed = render(&song)?;
    assert_ne!(wet, bypassed);
    step(&mut song, HistoryDirection::Undo)?;
    assert!(!chain.read(&song.core.snapshot())?.effects()[0].bypassed);
    assert_eq!(render(&song)?, wet);
    Ok(())
}

#[test]
fn detector_choices_offer_internal_instruments_and_returns_but_not_master_or_own_output()
-> Result<(), Error> {
    use crate::views::module::grid_choices::Row;
    let (song, chain) = song(Some(("compressor", "Compressor")))?;
    let comp = kinds(&song, chain)?[0].0;
    let rows = crate::views::module::grid_choices::detectors(&song.core.snapshot(), comp)?;
    fn row_key(row: &crate::views::module::grid_choices::Row) -> &str {
        match row {
            crate::views::module::grid_choices::Row::Choice(choice) => choice.key.as_str(),
            crate::views::module::grid_choices::Row::Group(group) => group.key.as_str(),
        }
    }
    let top_keys: Vec<_> = rows.iter().map(row_key).collect();
    assert_eq!(top_keys, ["internal", "instruments", "returns"]);
    // Own return bus only offers pre-effects (never post-effects or post-fader).
    let Row::Group(returns_group) = &rows[2] else {
        return Err("expected returns group".into());
    };
    let Row::Group(own_bus) = &returns_group.rows[0] else {
        return Err("expected own return bus group".into());
    };
    let own_positions: Vec<_> = own_bus.rows.iter().map(row_key).collect();
    assert_eq!(own_positions, ["pre-effects"]);
    Ok(())
}
