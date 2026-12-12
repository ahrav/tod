//! The liveness phase: faults stop, crashed slots are refilled, and the store clock moves past each expiry and
//! deadline that still holds work back.
