//! The source pattern and the selected clip's values.
use super::*;
use crate::components::toolbar;
use pert_ui::Icon;
use perty_project::timeline::LoopMode;

/// The pattern that new clips use, and how they use it.
pub(super) fn pattern(
    session: &Session,
    shared: &Shared,
    source: &ReadSignal<Option<PatternId>>,
    inspector: &roll::inspector::Inspector,
) -> Result<[Element; 3], RuntimeError> {
    let icons = &session.nav.icons.tools;
    let caption =
        source.map(|id| id.map_or_else(|| "–".to_owned(), |id| format!("P{}", id.as_u64())))?;
    let help = caption.map(|id| format!("{id} · Source pattern for new clips"))?;
    let source = toolbar::readout("roll-title", icons.pattern.clone(), caption, "P999", help);
    Ok([
        source,
        next_pattern(session, shared, inspector),
        toolbar::toggle(
            "independent",
            &shared.copy,
            Icon::Duplicate,
            "Give each new clip its own copy of the pattern",
        ),
    ])
}

/// The selected clip's length, transposition and gain.
pub(super) fn clip(session: &Session, shared: &Shared) -> Result<Vec<Element>, RuntimeError> {
    let nav = &session.nav;
    let icons = &nav.icons.tools;
    let selected = nav.objects.placement()?;
    let owner = session.owner.clone();
    let clip = ReadSignal::combine((&selected, &nav.objects.revision()), move |(id, _)| {
        let snapshot = owner.borrow().core.snapshot();
        let clip = snapshot
            .document()
            .data()
            .placements
            .iter()
            .find_map(|p| match p {
                Placement::Pattern(p) if Some(p.id) == *id => Some(p),
                _ => None,
            })?;
        Some((
            clip.loop_mode == LoopMode::Repeat,
            clip.length_override.is_some(),
            clip.transpose.as_semitones().as_f32(),
            clip.gain.as_gain().as_f32(),
        ))
    })?;
    let any = clip.map(Option::is_some)?;
    let edit = |action: &'static str| {
        let selected = selected.clone();
        let feedback = shared.message.clone();
        let owner = session.owner.clone();
        move || {
            let Some(id) = selected.get()? else {
                return feedback.set("Select a clip first".into());
            };
            feedback.set(
                drag::adjust(&owner, id, action)
                    .err()
                    .map_or_else(String::new, |e| e.to_string()),
            )
        }
    };
    let button = |action: &'static str, icon: pert_ui::IconSource, name, help| {
        let run = edit(action);
        toolbar::action(
            &format!("clip-{action}"),
            icon,
            name,
            help,
            any.clone(),
            move |_| run(),
        )
    };
    let repeat = edit("repeat");
    let repeat = pert_ui::Dynamic::new(clip.map(|c| (c.is_some(), c.is_some_and(|c| c.0)))?, {
        let icon = icons.clip_repeat.clone();
        let repeat = std::rc::Rc::new(repeat);
        move |_, &(any, on)| {
            let repeat = repeat.clone();
            let help = "Repeat the pattern until the clip ends";
            pert_ui::InlineToggle::controlled(on, help, move |_, _| repeat())
                .icon(icon.clone())
                .enabled(any)
                .key("clip-repeat")
        }
    })
    .key("repeat");
    let run = edit("natural");
    let natural = toolbar::action(
        "clip-natural",
        icons.clip_length.clone(),
        "Natural length",
        "Give the clip its pattern's own length again",
        clip.map(|c| c.is_some_and(|c| c.1))?,
        move |_| run(),
    );
    let pitch = toolbar::stepper(
        "clip-pitch",
        icons.transpose.clone(),
        clip.map(|c| c.map_or_else(|| "–".into(), |c| format!("{:+} st", c.2)))?,
        "+12 st",
        "Clip transposition in semitones",
        [
            button(
                "down",
                Icon::Remove.into(),
                "Lower pitch",
                "Lower the clip one semitone",
            ),
            button(
                "up",
                Icon::Add.into(),
                "Raise pitch",
                "Raise the clip one semitone",
            ),
        ],
    );
    let gain = toolbar::stepper(
        "clip-gain",
        icons.gain.clone(),
        clip.map(|c| c.map_or_else(|| "–".into(), |c| format!("{:.0}%", c.3 * 100.)))?,
        "100%",
        "Clip gain",
        [
            button(
                "softer",
                Icon::Remove.into(),
                "Lower gain",
                "Lower the clip gain by 10%",
            ),
            button(
                "louder",
                Icon::Add.into(),
                "Raise gain",
                "Raise the clip gain by 10%",
            ),
        ],
    );
    Ok([repeat, natural]
        .into_iter()
        .chain(pitch)
        .chain(gain)
        .collect())
}

fn next_pattern(
    session: &Session,
    shared: &Shared,
    inspector: &roll::inspector::Inspector,
) -> Element {
    let owner = session.owner.clone();
    let browser = session.nav.objects.clone();
    let feedback = shared.message.clone();
    let next_inspector = inspector.clone();
    let icon = session.nav.icons.tools.pattern_next.clone();
    let help = "Use the next pattern as the source for new clips";
    toolbar::action(
        "cycle-pattern",
        icon,
        "Next pattern",
        help,
        true,
        move |_| {
            let snapshot = owner.borrow().core.snapshot();
            let patterns = &snapshot.document().data().patterns;
            let current = browser.current(Workspace::Patterns)?;
            let next = patterns
                .iter()
                .position(|p| Some(Object::Pattern(p.id)) == current)
                .and_then(|i| patterns.get(i + 1))
                .or_else(|| patterns.first());
            let Some(next) = next else {
                return feedback.set("Create a bar in Patterns".into());
            };
            if browser.select(Object::Pattern(next.id))?.is_none() {
                return feedback.set("Source pattern removed".into());
            }
            next_inspector.pattern(next.id)?;
            feedback.set(String::new())
        },
    )
}
