//! Charge work and material before every transform step.
use super::*;

pub(crate) struct Ledger<'a> {
    pub(super) stream_domain: Option<GeneratorWindow>,
    pub(super) stream_rejections: Vec<NoteStreamRejection>,
    pub(super) limits: NoteTransformLimits,
    pub(super) work: NoteTransformWork,
    pub(super) random: Option<NoteRandomContext>,
    pub(super) probability_rejections: NoteMaterialCount,
    pub(super) script_rejections: NoteMaterialCount,
    pub(super) generation: Option<GenerationContext>,
    pub(super) arpeggiation: Option<ArpeggiationContext<'a>>,
}
impl Ledger<'_> {
    pub(crate) const fn work_capacity(&self) -> NoteTransformWork {
        self.limits.work
    }
    pub(crate) const fn material_capacity(&self) -> NoteMaterialCount {
        self.limits.material
    }

    pub(super) fn filter_stream(
        &mut self,
        notes: &mut Vec<NoteSourceRecord>,
        boundary: NoteStreamBoundary,
    ) -> Result<(), NoteTransformError> {
        let node = match boundary {
            NoteStreamBoundary::BeforeStage(node) => Some(node),
            NoteStreamBoundary::Input | NoteStreamBoundary::Output => None,
        };
        let Some(domain) = self.stream_domain else {
            return Ok(());
        };
        self.charge_work(NoteTransformWork::new(notes.len()), node)?;
        for note in notes.extract_if(.., |note| {
            note.onset() < domain.start() || note.onset() >= domain.end()
        }) {
            self.charge(node)?;
            let count =
                self.stream_rejections
                    .len()
                    .checked_add(1)
                    .ok_or(NoteTransformError::Work {
                        node,
                        capacity: self.limits.work,
                    })?;
            self.material(count, node)?;
            push_metadata(
                &mut self.stream_rejections,
                NoteStreamRejection::new(note, boundary),
                "stream rejections",
            )?;
        }
        Ok(())
    }
    pub(super) fn reject(
        &mut self,
        count: usize,
        node: Option<NodeId>,
    ) -> Result<(), NoteTransformError> {
        let total = self.probability_rejections.get().checked_add(count).ok_or(
            NoteTransformError::Work {
                node,
                capacity: self.limits.work,
            },
        )?;
        self.probability_rejections = NoteMaterialCount::new(total);
        Ok(())
    }
    pub(crate) fn charge(&mut self, node: Option<NodeId>) -> Result<(), NoteTransformError> {
        self.charge_work(NoteTransformWork::new(1), node)
    }
    pub(super) fn charge_work(
        &mut self,
        amount: NoteTransformWork,
        node: Option<NodeId>,
    ) -> Result<(), NoteTransformError> {
        let next = self
            .work
            .get()
            .checked_add(amount.get())
            .filter(|n| *n <= self.limits.work.get())
            .ok_or(NoteTransformError::Work {
                node,
                capacity: self.limits.work,
            })?;
        self.work = NoteTransformWork::new(next);
        Ok(())
    }
    pub(super) fn material(
        &self,
        count: usize,
        node: Option<NodeId>,
    ) -> Result<(), NoteTransformError> {
        if count > self.limits.material.get() {
            return Err(NoteTransformError::Material {
                node,
                required: NoteMaterialCount::new(count),
                capacity: self.limits.material,
            });
        }
        Ok(())
    }
    pub(crate) fn emit(
        &mut self,
        out: &mut MaterialBuffer,
        note: NoteSourceRecord,
        node: Option<NodeId>,
    ) -> Result<(), NoteTransformError> {
        if let Some(node) = node
            && note.duration().is_some_and(|duration| {
                note.onset()
                    .get()
                    .checked_add(i128::from(duration.as_u64()))
                    .is_none()
            })
        {
            return Err(NoteTransformError::Arithmetic { node });
        }
        // Merge-only emissions have already passed a node emission check or
        // come directly from validated authored u64 onset/end coordinates.
        let count = out
            .len()
            .checked_add(1)
            .ok_or(NoteTransformError::Material {
                node,
                required: NoteMaterialCount::new(usize::MAX),
                capacity: self.limits.material,
            })?;
        self.material(count, node)?;
        self.charge(node)?;
        if note.occurrence().path().len()
            > NoteMaterialPathSteps::for_graph(self.limits.graph)?.get()
        {
            return Err(NoteTransformError::StorageCapacity(
                "material occurrence path",
            ));
        }
        out.push(note)
    }
}
