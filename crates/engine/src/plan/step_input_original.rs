//! Frozen 7bb21a56 original Box owner/constructor/resolve/remap/equality.
//! Only type name, test visibility and enclosing wrappers adapted.
use super::*;
#[derive(Debug, Clone)]
pub(super) struct OriginalNodeStep {
    pub(super) kernel: Kernel,
    pub(super) node: NodeSlot,
    /// The prepared record the kernel reads, shared by every instance of the node.
    pub(super) prepared: PreparedSlot,
    pub(super) out: BufferSlot,
    /// The layout of the signal it writes.
    ///
    /// ADR-0041 clause 4: a kernel is **told** how many channels it has, and this is
    /// where the count comes from — the node's own output port, resolved at admission,
    /// rather than the stream's layout or the width of the region divided by the quantum.
    pub(super) out_layout: ChannelLayout,
    pub(super) io: Box<StepInputs>,
    pub(super) in_place_safe: bool,
    pub(super) role: NodeRole,
}
impl OriginalNodeStep {
    pub fn new(
        kernel: Kernel,
        node: NodeSlot,
        prepared: PreparedSlot,
        out: BufferSlot,
        out_layout: ChannelLayout,
        inputs: [Option<BufferSlot>; MAX_INPUTS],
        in_place_safe: bool,
    ) -> Self {
        let mut step = Self {
            kernel,
            node,
            prepared,
            out,
            out_layout,
            io: Box::new(StepInputs {
                auxiliary: [None; MAX_AUXILIARY_OUTPUTS],
                inputs,
                bindings: [InputBinding::Unpatched; MAX_INPUTS],
                order: [u8::MAX; MAX_INPUTS + 1 + MAX_AUXILIARY_OUTPUTS],
            }),
            in_place_safe,
            role: NodeRole::Unclassified,
        };
        // Ordered by slot index until the arena has run. Lowering's slots are virtual and
        // have no offset yet; [`Self::remap`] resolves the order again over the regions
        // they were assigned, which is the order the binding actually walks.
        step.resolve(&[]);
        step
    }
    fn resolve(&mut self, regions: &[BufferRegion]) {
        self.io.bindings = [InputBinding::Unpatched; MAX_INPUTS];
        for index in 0..MAX_INPUTS {
            let Some(Some(slot)) = self.io.inputs.get(index).copied() else {
                continue;
            };
            let binding = if slot == self.out {
                InputBinding::InPlace
            } else {
                let mirrored = (0..index).find(|earlier| {
                    self.io.inputs.get(*earlier).copied().flatten() == Some(slot)
                        && matches!(self.io.bindings.get(*earlier), Some(InputBinding::Distinct))
                });
                match mirrored {
                    Some(earlier) => InputBinding::Mirrors(earlier as u8),
                    None => InputBinding::Distinct,
                }
            };
            if let Some(entry) = self.io.bindings.get_mut(index) {
                *entry = binding;
            }
        }

        // The regions to borrow, ascending by where they sit in the arena. Insertion sort
        // stays small and allocation-free over the bounded step I/O list and runs once
        // per compile.
        let mut order: [(usize, u8); MAX_INPUTS + 1 + MAX_AUXILIARY_OUTPUTS] =
            [(usize::MAX, u8::MAX); MAX_INPUTS + 1 + MAX_AUXILIARY_OUTPUTS];
        let mut count = 0;
        let push = |at: usize, role: u8, order: &mut [(usize, u8)], count: &mut usize| {
            let mut position = *count;
            while position > 0
                && order
                    .get(position - 1)
                    .is_some_and(|(other, _)| *other > at)
            {
                let previous = order
                    .get(position - 1)
                    .copied()
                    .unwrap_or((usize::MAX, u8::MAX));
                if let Some(entry) = order.get_mut(position) {
                    *entry = previous;
                }
                position -= 1;
            }
            if let Some(entry) = order.get_mut(position) {
                *entry = (at, role);
            }
            *count += 1;
        };
        let position_of = |slot: BufferSlot| -> usize {
            regions
                .get(slot.index())
                .map_or(slot.index(), |region| region.offset())
        };
        push(position_of(self.out), 0, &mut order, &mut count);
        for index in 0..MAX_INPUTS {
            if !matches!(self.io.bindings.get(index), Some(InputBinding::Distinct)) {
                continue;
            }
            let Some(Some(slot)) = self.io.inputs.get(index).copied() else {
                continue;
            };
            push(position_of(slot), index as u8 + 1, &mut order, &mut count);
        }

        self.io.order = [u8::MAX; MAX_INPUTS + 1 + MAX_AUXILIARY_OUTPUTS];
        for (entry, (_, role)) in self.io.order.iter_mut().zip(order.iter()) {
            *entry = *role;
        }
    }
    pub(crate) fn remap(
        &mut self,
        out: BufferSlot,
        inputs: [Option<BufferSlot>; MAX_INPUTS],
        regions: &[BufferRegion],
    ) {
        self.out = out;
        self.io.inputs = inputs;
        // Resolved again rather than carried over: reuse is exactly what turns two
        // distinct slots into one, so a classification computed before the arena ran
        // would call an input distinct when it has just become the output's own. The
        // borrow order is resolved here too, because only now do the slots have offsets.
        self.resolve(regions);
    }
    fn same_kernel(&self, other: &Self) -> bool {
        self.kernel.is_same(other.kernel)
    }
}
impl PartialEq for OriginalNodeStep {
    fn eq(&self, other: &Self) -> bool {
        self.same_kernel(other)
            && self.node == other.node
            && self.out == other.out
            // The layout is part of what a step *does*: it becomes `NodeIo::channels`,
            // and two steps that differ in it hand their kernel a different arrangement
            // of the same region.
            && self.out_layout == other.out_layout
            && self.io.inputs == other.io.inputs
            && self.io.bindings == other.io.bindings
            && self.io.order == other.io.order
            && self.in_place_safe == other.in_place_safe
            && self.role == other.role
    }
}
