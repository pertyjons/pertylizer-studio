//! Card places and the view buttons of both grids.
use super::*;
use crate::song::Song;

impl GridLab {
    /// Where each module of the grid is in the window, with the canvas around them.
    fn cards(
        &self,
        view: Workspace,
    ) -> Result<(pert_ui::Rect, Vec<pert_ui::Rect>), Box<dyn std::error::Error>> {
        let host = self.host(view)?;
        let bounds = |id: &WidgetId| self.ui.bounds(id)?.ok_or(app_error("bounds".into()));
        let canvas = format!("{}-canvas", view.destination().0);
        let canvas = self.ui.find_descendant(&host, &canvas)?.ok_or("canvas")?;
        let mut cards = Vec::new();
        for id in self.ui.children(&canvas)? {
            if self.ui.key(&id)?.starts_with("node-") {
                cards.push(bounds(&id)?);
            }
        }
        Ok((bounds(&canvas)?, cards))
    }
    fn press(&mut self, view: Workspace, key: &str) -> TestResult {
        let button = self
            .ui
            .find_descendant(&self.host(view)?, key)?
            .ok_or("button")?;
        Driver::new(&mut self.ui).click(&button)?;
        Driver::new(&mut self.ui).settle()?;
        Ok(())
    }
}

fn apart(cards: &[pert_ui::Rect]) -> bool {
    cards.iter().enumerate().all(|(at, card)| {
        cards[..at].iter().all(|other| {
            let shared = card.intersection(*other);
            shared.width() < 1. || shared.height() < 1.
        })
    })
}

#[test]
fn grids_open_along_the_signal_and_arrange_into_view() -> TestResult {
    for (view, song) in [
        (Workspace::Modulation, Song::mod_grid_lab()),
        (Workspace::Notes, Song::note_grid_lab()),
    ] {
        let mut lab = GridLab::mount(song.map_err(app_error)?, Viewport::new(1280., 820., 1.)?)?;
        lab.open(view)?;
        let inside = |(canvas, cards): &(pert_ui::Rect, Vec<pert_ui::Rect>)| {
            cards.iter().all(|card| canvas.contains_rect(*card))
        };
        let opened = lab.cards(view)?;
        assert_eq!(opened.1.len(), 3);
        assert!(inside(&opened) && apart(&opened.1), "{view:?} {opened:?}");
        assert!(opened.1[0].x() < opened.1[1].x());

        let graph = lab
            .session
            .nav
            .objects
            .current(view)?
            .and_then(|o| o.grid())
            .ok_or("grid")?;
        for _ in 0..5 {
            let edit = if view == Workspace::Notes {
                let config = creation_presets()?.into_iter().nth(1).ok_or("preset")?;
                GridEdit::AddNote {
                    graph,
                    config,
                    position: None,
                }
            } else {
                let master = lab
                    .owner
                    .borrow()
                    .core
                    .snapshot()
                    .document()
                    .data()
                    .master
                    .id;
                let config =
                    perty_project::authoring::presentation::mod_grid::creation_presets(master)?
                        .into_iter()
                        .next()
                        .ok_or("preset")?;
                GridEdit::AddMod {
                    graph,
                    config: Box::new(config),
                    position: None,
                }
            };
            let grids = lab.session.nav.grids.clone();
            grids.submit(&mut lab.ui, view, edit).map_err(app_error)?;
            Driver::new(&mut lab.ui).settle()?;
            assert!(apart(&lab.cards(view)?.1));
        }
        let before = lab.owner.borrow().core.snapshot();
        for _ in 0..4 {
            lab.press(view, "grid-zoom-in")?;
        }
        assert!(!inside(&lab.cards(view)?));
        lab.press(view, "grid-zoom-fit")?;
        assert!(inside(&lab.cards(view)?));
        assert_eq!(
            lab.owner.borrow().core.snapshot().revision(),
            before.revision()
        );

        lab.press(view, "grid-zoom-in")?;
        lab.press(view, "grid-auto-arrange")?;
        let arranged = lab.cards(view)?;
        assert!(
            inside(&arranged) && apart(&arranged.1),
            "{view:?} {arranged:?}"
        );
        let after = lab.owner.borrow().core.snapshot();
        assert_ne!(after.revision(), before.revision());
        // Arranged again, nothing moves and nothing more can be undone.
        lab.press(view, "grid-auto-arrange")?;
        assert_eq!(
            lab.owner.borrow().core.snapshot().revision(),
            after.revision()
        );
        Driver::new(&mut lab.ui).chord(KeyChord::primary('z'), KeyCode::KeyZ)?;
        Driver::new(&mut lab.ui).settle()?;
        assert_eq!(
            lab.owner.borrow().core.snapshot().document().data().editor,
            before.document().data().editor
        );
    }
    Ok(())
}
