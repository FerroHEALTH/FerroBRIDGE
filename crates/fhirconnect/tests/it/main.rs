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

/// The answers of a test registry whose functions take one entry at a time,
/// join nothing, choose nothing, guard nothing and write no subject.
macro_rules! nothing_special {
    () => {
        fn writes_subject(&self, _code: &str) -> bool {
            false
        }

        fn among(
            &self,
            _code: &str,
            _element: &fhir_types::codec::Value,
            _others: &[&fhir_types::codec::Value],
        ) -> Result<
            Option<fhir_types::codec::Value>,
            fhirconnect::engine::traverse::functions::MappingCodeError,
        > {
            Ok(None)
        }

        fn joins(&self, _code: &str) -> bool {
            false
        }

        fn join(
            &self,
            code: &str,
            _held: Option<&fhir_types::codec::Value>,
            _told: &[fhir_types::codec::Value],
        ) -> Result<
            fhir_types::codec::Value,
            fhirconnect::engine::traverse::functions::MappingCodeError,
        > {
            Err(
                fhirconnect::engine::traverse::functions::MappingCodeError::Unknown {
                    code: String::from(code),
                },
            )
        }

        fn takes_whole_list(&self, _code: &str) -> bool {
            false
        }

        fn asks_the_target(&self, _code: &str) -> bool {
            false
        }

        fn names_a_medicine(&self, _code: &str) -> bool {
            false
        }

        fn chosen(
            &self,
            _code: &str,
            _entries: &[fhir_types::codec::Value],
            _resource: &fhir_types::codec::Value,
        ) -> Option<Vec<usize>> {
            None
        }

        fn aside(
            &self,
            _code: &str,
            _entry: &fhir_types::codec::Value,
        ) -> Option<fhirconnect::engine::outcome::Loss> {
            Some(fhirconnect::engine::outcome::Loss::NotStored)
        }

        fn admits(
            &self,
            _code: &str,
            _ports: &fhirconnect::engine::traverse::functions::Ports,
        ) -> Result<Option<bool>, fhirconnect::engine::traverse::functions::MappingCodeError> {
            Ok(None)
        }

        fn leaves_one_to_the_cell(&self, _code: &str) -> bool {
            false
        }

        fn reads(&self, _code: &str) -> &'static [&'static str] {
            &[]
        }

        fn to_subject(
            &self,
            code: &str,
            _element: &fhir_types::codec::Value,
        ) -> Result<
            Vec<fhirconnect::engine::subject::SubjectIdentifier>,
            fhirconnect::engine::traverse::functions::MappingCodeError,
        > {
            Err(
                fhirconnect::engine::traverse::functions::MappingCodeError::Unknown {
                    code: String::from(code),
                },
            )
        }
    };
}

mod action_time;
mod another_subject;
mod condition_instance;
mod condition_outside;
mod corpus;
mod derive;
mod empty_occurrences;
mod engine;
mod eu_condition;
mod eu_lab_composition;
mod eu_laboratory;
mod eu_mpd;
mod eu_mpd_released;
mod eu_mpd_sequence;
mod eu_mpd_timing;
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
