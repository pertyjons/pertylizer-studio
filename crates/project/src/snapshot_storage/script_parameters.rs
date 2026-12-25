//! Exhaustive ownership traversal; inline Copy values cannot own heap storage.
use super::*;
crate::snapshot_storage::scalar!(ScriptKnobValue, ScriptStoredValue);
crate::snapshot_storage::fields!(ScriptParameterState { history, values });
crate::snapshot_storage::fields!(ParameterStateInput { history, values });
