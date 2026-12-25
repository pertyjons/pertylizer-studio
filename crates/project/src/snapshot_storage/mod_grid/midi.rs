//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
crate::snapshot_storage::scalar!(
    ModMidiCcVersion,
    ModMidiChannelRequest,
    ModMidiChannelSelection
);
