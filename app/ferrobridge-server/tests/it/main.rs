// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Integration tests through the library run path the binary shares.

#![allow(
    clippy::panic_in_result_fn,
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "test assertions"
)]
#![allow(
    clippy::indexing_slicing,
    reason = "indexing a serde_json::Value answers Null rather than panicking, and it is how a case reads a response body (<https://docs.rs/serde_json/1/serde_json/enum.Value.html#impl-Index%3CI%3E-for-Value>)"
)]

mod audit;
mod book_tutorial;
mod boot;
mod cdm;
mod cdr;
mod change_feed;
mod cli_reference;
mod commands;
mod config;
mod conform;
mod consent;
mod console;
mod console_routes;
mod etl;
mod events;
mod facade;
mod facade_bound_e2e;
mod facade_demographic_e2e;
mod facade_e2e;
mod facade_on_record;
mod facade_party_address;
mod facade_party_death;
mod facade_party_delete;
mod facade_party_meaning;
mod facade_party_search_e2e;
mod facade_party_update;
mod facade_person_e2e;
mod facade_professional_e2e;
mod failures;
mod fhir_omop;
mod gives_way;
mod hl7v2;
mod http;
mod inbound;
mod ingest;
mod ingest_results;
mod kds;
mod lane_templates;
mod mapping_adl;
mod mapping_check;
mod mapping_claims;
mod mapping_walk;
mod memory_store;
mod misfiled;
mod noted_measurements;
mod older_pseudonyms;
mod omop;
mod one_place;
mod operations;
mod operator;
mod ordinary_day;
mod post_quantum;
mod pseudonym_cache;
mod quality;
mod readiness;
mod run;
mod search_e2e;
mod setup;
mod several_dosages;
mod several_studies;
mod shipped_parties;
mod shipped_sets;
mod shipped_signature;
mod shutdown;
mod sources;
mod store;
mod structuremap;
mod support;
mod telemetry;
mod terminology_cache;
mod terminology_oauth;
mod usage_report;
mod withdrawal;
mod yellow_button_e2e;
