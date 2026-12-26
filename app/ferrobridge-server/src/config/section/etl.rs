// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `[etl]` section.
//!
//! No specification governs the configuration: our own design.

#![cfg_attr(
    feature = "schema",
    expect(
        clippy::disallowed_types,
        reason = "the `schema` feature's schemars derive expands to serde_json::Map"
    )
)]

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The OMOP ETL job.
///
/// The queries are parsed and checked when the configuration loads, so a
/// query the runner cannot read refuses the start of any job.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Etl {
    /// The AQL that selects each composition whole, aliased `ehr_id`,
    /// `versioned_object_uid`, `version_uid` and `composition`.
    pub aql: String,
    /// How many rows one page of a query asks for.
    pub page_size: u32,
    /// The `*_type_concept_id` the mappings write; no default, because it
    /// records a provenance only the deployment knows.
    pub type_concept_id: Option<i32>,
    /// The `period_type_concept_id` of every observation period.
    pub observation_period_type_concept_id: Option<i32>,
    /// The name of the system whose FHIR resources `etl fhir` loads, such as
    /// `clinic-a`; no default, because it is part of the key of every row, and the
    /// ids of two systems may be equal.
    pub source: Option<String>,
    /// The time zone every date and datetime is written in, an IANA
    /// name such as `Europe/Amsterdam` or `UTC`; no default, because one
    /// database holds one zone and only the deployment knows it.
    pub time_zone: Option<String>,
    /// The visit derivation, off until its section is present.
    pub visits: Option<EtlVisits>,
    /// What a run does with a composition the CDR reports deleted: `remove`
    /// or `report`.
    pub deletions: String,
    /// The OHDSI `vocabulary_id` each terminology id names, a URI or an OID
    /// among them, added over the engine's defaults.
    pub vocabulary_aliases: BTreeMap<String, String>,
    /// The OHDSI `vocabulary_id`s each FHIR code system URI is looked up in by
    /// `etl fhir`, an empty list for a system OHDSI has no vocabulary for; a
    /// system it does not name is settled by the guide's maps where they can.
    pub code_systems: BTreeMap<String, Vec<String>>,
    /// Whether `etl run` runs the ported Data Quality Dashboard checks over
    /// the tables it wrote once the load is done.
    pub quality_checks: bool,
    /// Which rows of the derived tables a run rebuilds: `owned_persons`, the
    /// rows of the persons the bridge writes, or `whole_table`.
    pub derived_tables: String,
}

impl Default for Etl {
    fn default() -> Self {
        Self {
            aql: String::new(),
            page_size: 100,
            type_concept_id: None,
            observation_period_type_concept_id: None,
            source: None,
            time_zone: None,
            visits: None,
            // NOTE: no specification governs this: our own design; keeping the rows of a
            // record the source deleted is the defect, so a confirmed deletion removes them.
            deletions: String::from("remove"),
            vocabulary_aliases: BTreeMap::new(),
            code_systems: BTreeMap::new(),
            quality_checks: false,
            // NOTE: no specification governs this: our own design; another ETL's derived rows
            // survive a run unless the deployment says the bridge is the only writer.
            derived_tables: String::from("owned_persons"),
        }
    }
}

/// The visit derivation of the OMOP ETL job.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct EtlVisits {
    /// The AQL aliased `ehr_id`, `visit_source`, `visit_start` and
    /// `visit_end`. When `visit_start` is `c/context/start_time/value`, select
    /// `c/feeder_audit AS visit_audit` too: a row whose start the bridge filled
    /// in is then refused. Without it such a start opens a visit, and
    /// `config check` and the report of each run warn of it.
    pub aql: String,
    /// The `visit_concept_id` every visit carries.
    pub visit_concept_id: Option<i32>,
    /// The `visit_type_concept_id` every visit carries.
    pub visit_type_concept_id: Option<i32>,
}
