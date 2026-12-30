use super::*;
use crate::document::Error;

#[test]
fn a_clip_names_its_pattern_and_only_what_differs() -> Result<(), Error> {
    let song = crate::song::Song::mod_grid_lab()?;
    let snapshot = song.core.snapshot();
    let placement = (snapshot.document().data().placements.iter())
        .find_map(|placement| match placement {
            Placement::Pattern(p) => Some(p.clone()),
            _ => None,
        })
        .ok_or("placement")?;
    let id = placement.pattern;
    let mut clip = Clip {
        length: TickSpan::new(3840),
        bar: Some(std::rc::Rc::new(Bar::grid(&snapshot, id)?)),
        name: "Verse".into(),
        shared: false,
        placement,
    };
    clip.placement.loop_mode = LoopMode::Clip;
    let plain = format!("P{} · Verse", id.as_u64());
    assert_eq!(clip.label(), plain);

    clip.shared = true;
    clip.placement.loop_mode = LoopMode::Repeat;
    clip.placement.transpose = perty_core::units::Semitones::new(-2.)?.try_into()?;
    clip.bar = None;
    assert_eq!(
        clip.label(),
        format!("{plain} · linked · repeat · -2 st · view only")
    );
    Ok(())
}
