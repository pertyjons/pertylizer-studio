//! The menu that copies, replaces and clears all the points of a lane.
use super::*;
use crate::app::curves::clipboard::{Copied, count};
use crate::components::status::Message;

impl Curves {
    pub(super) fn lane_actions(
        &self,
        ui: &impl StateOwner,
        revision: ProjectRevision,
        owner: Owner,
        lane: &Lane,
        (stepped, copied): (bool, bool),
        end: TickSpan,
    ) -> Result<Element, Error> {
        let end = matches!(owner, Owner::Pattern(_)).then_some(end);
        let filled = !lane.points.is_empty();
        let lane = Rc::new(lane.clone());
        let (copy, held) = (self.clone(), lane.clone());
        let copying = MenuItem::new("copy-points", "Copy all points", move |_| {
            copy.copied.set(Some(Copied::new(&held.points, stepped)))?;
            copy.message
                .set(Message::info(format!("Copied {}", count(&held.points))))
        });
        let (paste, held) = (self.clone(), lane.clone());
        let pasting = MenuItem::new(
            "paste-points",
            "Replace all with copied points",
            move |_| {
                let Some(copied) = paste.copied.get()? else {
                    return Ok(());
                };
                match copied.fit(stepped, end) {
                    Ok(points) => paste.replace(revision, owner, &held, points, "Pasted"),
                    Err(error) => paste.message.set(Message::error(error)),
                }
            },
        );
        let (clear, held) = (self.clone(), lane.clone());
        let clearing = MenuItem::new("clear-points", "Remove all points", move |_| {
            clear.replace(revision, owner, &held, &[], "Removed")
        });
        Ok(toolbar::explained(
            "lane-points",
            Menu::new(
                ui,
                "Points",
                vec![
                    copying.enabled(filled),
                    pasting.enabled(copied),
                    MenuItem::separator(),
                    clearing.enabled(filled),
                ],
            )?,
            "Copy all points to another lane, or remove them and keep the lane",
        ))
    }

    /// Gives a lane other points, and tells how many. The same points are no edit.
    fn replace(
        &self,
        revision: ProjectRevision,
        owner: Owner,
        lane: &Lane,
        points: &[Knot],
        verb: &str,
    ) -> Result<(), RuntimeError> {
        if self.snapshot().revision() != revision {
            return self.message.set("Project changed. Try again".into());
        }
        if lane.points != points {
            if !self.save(revision, |_| owner.update(lane, points))? {
                return Ok(());
            }
            self.picked.set(Picked::default())?;
        }
        let told = if points.is_empty() {
            &lane.points
        } else {
            points
        };
        self.message
            .set(Message::info(format!("{verb} {}", count(told))))
    }
}
