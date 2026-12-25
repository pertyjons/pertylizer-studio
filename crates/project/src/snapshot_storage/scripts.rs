//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
crate::snapshot_storage::scalar!(ScriptParameterId, ScriptDomain, ScriptDefinitionVersion);
crate::snapshot_storage::fields!(ScriptParameterReservation { name, id });
crate::snapshot_storage::fields!(ScriptParameterHistory { next, entries });
crate::snapshot_storage::fields!(HistoryInput { next, entries });
crate::snapshot_storage::tuple!(ScriptSourceText);
crate::snapshot_storage::fields!(ScriptDefinition {
    version,
    domain,
    source,
    state,
    parameter_state,
    bindings
});
