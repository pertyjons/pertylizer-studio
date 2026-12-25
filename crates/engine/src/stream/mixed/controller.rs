//! Live MIDI control changes through the private mixed owner (Phase 9).
//!
//! # Ownership
//!
//! A control change is a source message like a bend. The host mints its source packet and
//! frontier; the bridge holds it in one stage cell with no protected place, and coalesces
//! a newer change of the same controller and channel into that cell while it is still
//! staged at the same stamp with no later change of the controller number between them.
//! Pump forwards it in the source's FIFO order at the common execution stamp. The
//! merger mints it into one ordinary command place, which never includes a place reserved
//! for a release, a lift or the Panic, and reserves exactly the credits its bound cells
//! need, at most [`CONTROLLER_CREDITS`], from the budget the store withholds from ordinary
//! traffic before it mints; a change no cell binds reserves none. Arm refuses an owner
//! whose budget cannot cover the largest change its table allows, so a reservation never
//! waits for credits that cannot exist. Audio returns the
//! unused credits when it serves the command and each written one when its entry drains.
//! The result names the command and settles its packet; teardown names it like any other.
//!
//! # Plan binding
//!
//! The command names no plan slot: it carries the controller number, the channel and the
//! value each of the change's two cells receives. Audio resolves both cells against the
//! route table bound with the plan in force — sorted and keyed cold, two binary searches
//! in `occurrence/hot.rs`, no allocation — and offers at most two controller writes. No cell crosses a
//! continuation: both proof laws refuse Controller nodes, and control refuses a successor
//! or an owner holding a cell by name, so every edit of such a plan is the explicit
//! whole-owner reset. Its successor brings its own table, each source seeded cold from
//! the host's retained state before the successor renders.

#![cfg_attr(
    not(feature = "mixed-transfer-rehearsal"),
    allow(
        dead_code,
        reason = "only the rehearsal bridge stages and coalesces live control changes"
    )
)]

use crate::host::mixed_targets::MixedControllerRoute;

use super::{
    MixedControlQueues, MixedIngressCommandId, MixedIngressIdentityFault, MixedIngressOriginId,
    MixedIngressQueueCount, MixedIngressRequest, MixedIngressSubmitError, MixedOneShotControl,
};
use crate::quantities::MidiChannel;
use crate::{
    controller::MidiCcNumber, ingress::IngressRefused, quantities::NormalizedValue,
    time::SampleTime,
};
use std::sync::atomic::Ordering;

/// Store entries one control change may write: its channel's cell and its omni cell.
pub(super) const CONTROLLER_CREDITS: MixedIngressQueueCount = MixedIngressQueueCount(2);

/// Whether `routes`, sorted by cell, binds `cell`.
fn binds(routes: &[MixedControllerRoute], cell: [u8; 2]) -> bool {
    routes
        .binary_search_by_key(&cell, |route| route.cell)
        .is_ok()
}

/// The credits `write` needs in the plan whose cells `routes` binds: one per cell it
/// writes that the plan binds. A change no cell binds needs none.
pub(super) fn needed_credits(
    routes: &[MixedControllerRoute],
    write: MixedControllerWrite,
) -> MixedIngressQueueCount {
    let [channel_cell, omni_cell] = write.cells;
    let channel = usize::from(write.channel_value.is_some() && binds(routes, channel_cell));
    let omni = usize::from(write.omni_value.is_some() && binds(routes, omni_cell));
    MixedIngressQueueCount(channel + omni)
}

/// The most credits any one change can need in the plan whose cells `routes` binds: per
/// controller number, one for a bound channel cell and one for a bound omni cell.
pub(super) fn largest_fanout(routes: &[MixedControllerRoute]) -> usize {
    let mut largest = 0;
    for route in routes {
        let [controller, _] = route.cell;
        let channel = routes
            .iter()
            .any(|other| other.cell[0] == controller && other.cell[1] != 0);
        let omni = binds(routes, [controller, 0]);
        largest = largest.max(usize::from(channel) + usize::from(omni));
    }
    largest
}

/// One live MIDI control change as the mixed owner applies it: the controller number, the
/// channel it arrived on, and the value each of its two cells receives. A cell given no
/// value is left as it is.
#[derive(Clone, Copy, Debug, PartialEq)]
#[must_use]
pub struct MixedControllerWrite {
    controller: MidiCcNumber,
    channel: MidiChannel,
    pub(super) channel_value: Option<NormalizedValue>,
    pub(super) omni_value: Option<NormalizedValue>,
    /// The two cells' route keys, computed cold: `[controller, channel]` and
    /// `[controller, 0]` for omni.
    pub(super) cells: [[u8; 2]; 2],
}

impl MixedControllerWrite {
    /// A control change as received: its channel's cell and its omni cell both take `value`.
    pub const fn received(
        controller: MidiCcNumber,
        channel: MidiChannel,
        value: NormalizedValue,
    ) -> Self {
        Self::cells(controller, channel, Some(value), Some(value))
    }

    /// Write only the given cells: `channel_value` into `(controller, channel)` and
    /// `omni_value` into `(controller, omni)`.
    pub const fn cells(
        controller: MidiCcNumber,
        channel: MidiChannel,
        channel_value: Option<NormalizedValue>,
        omni_value: Option<NormalizedValue>,
    ) -> Self {
        Self {
            controller,
            channel,
            channel_value,
            omni_value,
            cells: [
                [controller.as_u8(), channel.as_u8()],
                [controller.as_u8(), 0],
            ],
        }
    }

    /// The controller number.
    pub const fn controller(self) -> MidiCcNumber {
        self.controller
    }

    /// The channel the change arrived on.
    pub const fn channel(self) -> MidiChannel {
        self.channel
    }

    /// The value of the channel's cell, if written.
    pub const fn channel_value(self) -> Option<NormalizedValue> {
        self.channel_value
    }

    /// The value of the omni cell, if written.
    pub const fn omni_value(self) -> Option<NormalizedValue> {
        self.omni_value
    }

    /// This write followed by `later`: each cell keeps `later`'s value where it has one.
    pub(super) fn then(self, later: Self) -> Self {
        Self {
            channel_value: later.channel_value.or(self.channel_value),
            omni_value: later.omni_value.or(self.omni_value),
            ..later
        }
    }
}

/// How audio applied one control change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct MixedControllerApplied {
    /// Controller entries written: the bound cells the change named, at most two.
    pub(super) written: usize,
}

/// Why audio refused one control change; a refusal changed nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MixedControllerRefused {
    /// The command carried fewer credits than its bound cells need: a forged command.
    Credits,
    /// The store refused the writes.
    Ingress(IngressRefused),
}

/// Why the merger did not mint a control change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MixedControllerSubmitError {
    Halted,
    Full,
    Credits {
        needed: MixedIngressQueueCount,
        available: MixedIngressQueueCount,
    },
    IdentityExhausted,
    PhysicalPush,
    BehindPanic(SampleTime),
}

impl MixedOneShotControl {
    /// [`Self::submit_controller_via`] through the private rehearsal's own queues.
    #[cfg(all(test, feature = "simulated-ingress"))]
    pub(super) fn submit_controller(
        &mut self,
        origin: MixedIngressOriginId,
        at: SampleTime,
        write: MixedControllerWrite,
    ) -> Result<(MixedIngressCommandId, MixedIngressRequest), MixedControllerSubmitError> {
        self.submit_controller_via(&mut super::EmbeddedQueues, origin, at, write)
    }

    /// Mint one control change into an ordinary command place with its credits. A
    /// shortage changes nothing; a failed physical push retains the command and halts.
    pub(super) fn submit_controller_via<Q: MixedControlQueues>(
        &mut self,
        queues: &mut Q,
        origin: MixedIngressOriginId,
        at: SampleTime,
        write: MixedControllerWrite,
    ) -> Result<(MixedIngressCommandId, MixedIngressRequest), MixedControllerSubmitError> {
        if self.ingress_halt.load(Ordering::Acquire) {
            return Err(MixedControllerSubmitError::Halted);
        }
        if self.command_id_exhausted() {
            self.terminal_identity_refusal(MixedIngressIdentityFault::CommandId);
            return Err(MixedControllerSubmitError::IdentityExhausted);
        }
        if self.ingress_room() == 0 {
            return Err(MixedControllerSubmitError::Full);
        }
        // Exactly what the cells of this owner's plan need: no cell crosses a
        // continuation and a reset brings a new merger, so audio serves it against the
        // same table. Arm proved the budget covers the largest one.
        let needed = needed_credits(&self.control.controllers, write);
        self.reserve_bend_credits(needed)
            .map_err(|available| MixedControllerSubmitError::Credits { needed, available })?;
        let request = MixedIngressRequest::Controller { origin, at, write };
        match self.submit_ingress_with(queues, request, needed) {
            Ok(command) => Ok((command, request)),
            Err(MixedIngressSubmitError::PhysicalPush { .. }) => {
                Err(MixedControllerSubmitError::PhysicalPush)
            }
            Err(MixedIngressSubmitError::Halted(_)) => {
                self.unreserve_bend_credits(needed);
                Err(MixedControllerSubmitError::Halted)
            }
            Err(MixedIngressSubmitError::Full(_)) => {
                self.unreserve_bend_credits(needed);
                Err(MixedControllerSubmitError::Full)
            }
            #[cfg(any(test, feature = "mixed-transfer-rehearsal"))]
            Err(MixedIngressSubmitError::BehindPanic { panic_at, .. }) => {
                self.unreserve_bend_credits(needed);
                Err(MixedControllerSubmitError::BehindPanic(panic_at))
            }
            Err(MixedIngressSubmitError::IdentityExhausted(_)) => {
                self.unreserve_bend_credits(needed);
                Err(MixedControllerSubmitError::IdentityExhausted)
            }
        }
    }
}
