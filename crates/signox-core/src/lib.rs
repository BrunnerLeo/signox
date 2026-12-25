//! Signox scheduling rules.
//!
//! This crate is the reference implementation of "which playlist should this
//! display show at instant T". The Android player carries a Kotlin port of the
//! same algorithm; both are held to the vectors in `testdata/`.

mod schedule;

pub use schedule::{Resolution, Rule, RuleError, Schedule, Segment, resolve, time_zone, timeline};
