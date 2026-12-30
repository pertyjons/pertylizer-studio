//! The script editor window of a patch.
use super::*;

impl Palette {
    /// Writes a Script's draft and bindings as one edit, and says what the
    /// Script holds now.
    fn apply_script(
        &self,
        ui: &mut Runtime,
        instrument: &str,
        node: NodeId,
        draft: &str,
        bindings: &script_editor::Bindings,
    ) -> Result<&'static str, Error> {
        let editor = self
            .instruments
            .get(instrument)
            .ok_or("The Script's instrument is closed")?;
        let root = self.root.borrow().clone().ok_or("Studio is closed")?;
        let host = ui
            .find_descendant(&root, &format!("slot-{instrument}"))?
            .ok_or("Canvas closed")?;
        let mut song = editor.song.borrow_mut();
        let initial = song.core.snapshot();
        let instance = initial
            .document()
            .data()
            .instruments
            .iter()
            .find(|i| i.id == editor.id)
            .ok_or("Instrument removed")?;
        let graph = [&instance.patch.graph, &instance.channel.inserts]
            .into_iter()
            .find(|g| g.nodes.iter().any(|n| n.id == node))
            .ok_or("The Script was removed")?;
        let NodeDefinition::Script(definition) = &graph
            .nodes
            .iter()
            .find(|n| n.id == node)
            .ok_or("The Script was removed")?
            .definition
        else {
            return Err("The module is not a Script".into());
        };
        let operations =
            crate::scripting::script::operations(graph, node, definition, draft, bindings)?;
        if operations.is_empty() {
            return Ok("Nothing to apply.");
        }
        let check = crate::scripting::script::check(definition.domain(), draft);
        song.apply_all(AtomicEdit::new(operations))?;
        let updated = song.core.snapshot();
        drop(song);
        self.settle(ui, instrument, editor, &updated, Some(node), &host)?;
        Ok(if !check.compiled {
            "Applied. The source does not compile: the Script has no parameters and does not \
             run until it does."
        } else if !check.plays {
            "Applied. Playback refuses a source or an output that the Script uses. It does not \
             run until you remove it."
        } else if check.references.iter().any(|r| !bindings.contains_key(r)) {
            "Applied. A reference is unbound: the Script does not run until it is bound."
        } else {
            "Applied."
        })
    }

    /// The Script editor's content: the Script the canvas last opened, or how
    /// to open one. Apply's outcome stays below it.
    pub fn script_editor(self: Rc<Self>) -> Element {
        let editing = &self.editing;
        let feedback = self.feedback.clone();
        let palette = Rc::downgrade(&self);
        let (shown, said) = (editing.clone(), feedback.clone());
        let content = Dynamic::new(editing.read_only(), move |cx, target| {
            let Some(target) = target.clone() else {
                return crate::components::panels::inspector::empty(
                    "Choose Edit source on a Script card.",
                );
            };
            let Some(palette) = palette.upgrade() else {
                return Label::new("Studio is closed").key("error");
            };
            match palette.open_script(cx, &target, &shown, &said) {
                Ok(element) => element,
                Err(error) => Label::new(error.to_string()).key("error"),
            }
        });
        // An outcome is shown only beside the Script it was for.
        let said = match ReadSignal::combine(
            (&editing.read_only(), &feedback.read_only()),
            |(shown, feedback)| match (shown, feedback) {
                (Some(shown), Some((target, text))) if shown.same_script(target) => text.clone(),
                _ => String::new(),
            },
        ) {
            Ok(said) => said,
            Err(error) => return Label::new(error.to_string()).key("script"),
        };
        Column::new([
            content.key("session").with_grow(1),
            Label::new(said)
                .style(pert_ui::TextStyle::Caption)
                .key("feedback"),
        ])
        .gap(8)
        .key("script")
    }

    fn open_script(
        self: &Rc<Self>,
        cx: &pert_ui::DescribeContext<'_>,
        target: &Editing,
        editing: &Signal<Option<Editing>>,
        feedback: &Signal<Feedback>,
    ) -> Result<Element, Error> {
        let editor = self
            .instruments
            .get(&target.instrument)
            .ok_or("The Script's instrument is closed")?;
        let snapshot = editor.song.borrow().core.snapshot();
        let instance = snapshot
            .document()
            .data()
            .instruments
            .iter()
            .find(|i| i.id == editor.id)
            .ok_or("Instrument removed")?;
        let graph = [&instance.patch.graph, &instance.channel.inserts]
            .into_iter()
            .find(|g| g.nodes.iter().any(|n| n.id == target.node))
            .ok_or("The Script was removed")?;
        // Cards are named over the voice and then the inserts in their order.
        let inserts = &instance.channel.inserts;
        let ordered = instance
            .channel
            .insert_order
            .iter()
            .filter_map(|id| inserts.nodes.iter().find(|n| n.id == *id));
        let names =
            crate::views::patch::PatchNames::new(instance.patch.graph.nodes.iter().chain(ordered))?;
        let reload = {
            let (editing, target) = (editing.clone(), target.clone());
            move || {
                editing.set(Some(Editing {
                    generation: target.generation + 1,
                    ..target.clone()
                }))
            }
        };
        let apply: script_editor::Apply = {
            let palette = Rc::downgrade(self);
            let (target, feedback, reload) = (target.clone(), feedback.clone(), reload.clone());
            Rc::new(move |cx, draft, bindings| {
                let (palette, target, feedback, reload) = (
                    palette.clone(),
                    target.clone(),
                    feedback.clone(),
                    reload.clone(),
                );
                cx.defer(move |ui| {
                    let palette = palette.upgrade().ok_or(RuntimeError::Unmounted)?;
                    let applied = palette.apply_script(
                        ui,
                        &target.instrument,
                        target.node,
                        &draft,
                        &bindings,
                    );
                    match applied {
                        Ok(said) => {
                            feedback.set(Some((target.clone(), said.to_owned())))?;
                            reload()
                        }
                        Err(error) => feedback.set(Some((target.clone(), error.to_string()))),
                    }
                })
                .map(|_| ())
            })
        };
        let revert: script_editor::Revert = {
            let (feedback, editing) = (feedback.clone(), editing.clone());
            let (song, target) = (editor.song.clone(), target.clone());
            Rc::new(move |_| {
                feedback.set(None)?;
                let snapshot = song.borrow().core.snapshot();
                let mut instruments = snapshot.document().data().instruments.iter();
                if instruments.any(|entry| entry.has_module(target.node)) {
                    return reload();
                }
                // Undo or redo took the Script, so there is no source to go back to.
                song.borrow().script_draft.replace(None);
                editing.set(None)
            })
        };
        let (element, draft) = script_editor::editor(
            cx,
            graph,
            target.node,
            &names,
            &self.icons,
            script_editor::Actions { apply, revert },
        )?;
        (editor.song.borrow().script_draft).replace(Some(crate::song::drafts::ScriptDraft {
            instrument: editor.id,
            node: target.node,
            text: draft.text,
            bindings: draft.bindings,
        }));
        Ok(element)
    }

    /// Keep a private draft intact and flag changed source or bindings only
    /// after every affected view has followed the history operation.
    pub(in crate::app) fn warn_script(&self, old: &ProjectSnapshot) -> Result<(), RuntimeError> {
        let Some(target) = self.editing.get()? else {
            return Ok(());
        };
        let Some(editor) = self.instruments.get(&target.instrument) else {
            return Ok(());
        };
        let script = |snapshot: &ProjectSnapshot| {
            let instance = snapshot
                .document()
                .data()
                .instruments
                .iter()
                .find(|i| i.id == editor.id)?;
            instance
                .patch
                .graph
                .nodes
                .iter()
                .chain(&instance.channel.inserts.nodes)
                .find(|n| n.id == target.node)
                .map(|n| n.definition.clone())
        };
        let current = script(&editor.song.borrow().core.snapshot());
        if script(old) == current {
            return Ok(());
        }
        let message = if current.is_some() {
            "Script changed. Draft retained. Revert to load the current source."
        } else {
            "Script removed by history. Draft retained. Restore the Script before applying."
        };
        self.feedback.set(Some((target, message.to_owned())))
    }
}
