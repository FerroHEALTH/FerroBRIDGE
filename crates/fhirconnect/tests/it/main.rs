// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Integration tests: the crate's pinned specification version agrees with
//! the pin matrix, the vendored mapping library runs through all three
//! validation layers, and one context of it compiles into one program.

#![allow(clippy::panic_in_result_fn, reason = "test assertions")]

/// A JSON snapshot with every object's members sorted by name, so it holds
/// whatever order the parsed map keeps: `serde_json` keeps insertion order only
/// under its `preserve_order` feature, which some builds of the workspace
/// turn on and others do not.
macro_rules! json_snapshot {
    ($($arg:tt)*) => {{
        let mut settings = insta::Settings::clone_current();
        settings.set_sort_maps(true);
        let _bound = settings.bind_to_scope();
        insta::assert_json_snapshot!($($arg)*)
    }};
}

mod action_time;
mod another_subject;
mod condition_instance;
mod condition_outside;
mod corpus;
mod derive;
mod engine;
mod eu_condition;
mod eu_lab_composition;
mod eu_laboratory;
mod eu_mpd;
mod eu_patient;
mod eu_test_result;
mod event_time;
mod events;
mod fall;
mod folded_event_time;
mod kds_coding;
mod laborauftrag;
mod laws;
mod leave_anchor;
mod library;
mod locations;
mod mapping_library;
mod medikationsverabreichung;
mod model;
mod operations;
mod person;
mod person_pseudo;
mod pins;
mod prozedur;
mod published;
mod readiness;
mod repeated_start;
mod resolve;
mod roundtrip;
mod shared_place;
mod split_outside;
mod studienteilnahme;
mod support;
mod term_mapping;
mod todesursache;
mod tree;
mod two_roots;
mod unread;
mod vitalstatus;
