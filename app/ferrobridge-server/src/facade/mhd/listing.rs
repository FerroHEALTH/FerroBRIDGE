// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The document compositions of one EHR, or of one CONTRIBUTION: the latest
//! version of every composition of a template a Composition context maps,
//! each bound to its Composition's logical id.

#![expect(
    clippy::disallowed_types,
    reason = "the FHIR facade reads and writes FHIR resources as JSON at its wire"
)]

use std::collections::BTreeMap;

use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::generated::query::AdhocQueryExecute;
use openehr_its::rest::generated::query::ResultSetRow;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_term::codes::VersionLifecycleState;

use crate::cdr::CdrClient;
use crate::cdr::drafts::Given;
use crate::cdr::drafts::bound;
use crate::cdr::drafts::finished_below;
use crate::cdr::drafts::is_withheld;
use crate::cdr::ids::EhrId;
use crate::cdr::query::PageSize;
use crate::facade::Facade;
use crate::facade::draft;
use crate::facade::handlers::read::COMPOSITION;
use crate::facade::handlers::write::refuse;
use crate::facade::programs::Loaded;
use crate::facade::reply::Refusal;
use crate::facade::status;
use crate::identity::FhirResourceId;
use crate::identity::record::CompositionBinding;

/// The latest version of every composition of one template in one EHR, a draft
/// or not, each with its lifecycle state in the last column.
// NOTE: AQL 1.1.0 §6 `versionPredicate`: under `VERSION [LATEST_VERSION]` no superseded or deleted
// version is read.
const BY_EHR: &str = "SELECT e/ehr_id/value, v/uid/value AS version_uid, v/contribution/id/value, \
v/commit_audit/time_committed/value, v/commit_audit/system_id, c, \
v/lifecycle_state/defining_code/code_string AS version_state \
FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c \
WHERE e/ehr_id/value = $ehr_id AND c/archetype_details/template_id/value = $template_id \
ORDER BY v/uid/value";

/// The versions a list names, up to its value list.
const BY_VERSION: &str = "SELECT e/ehr_id/value, v/uid/value AS version_uid, v/contribution/id/value, \
v/commit_audit/time_committed/value, v/commit_audit/system_id, c \
FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c \
WHERE e/ehr_id/value = $ehr_id AND c/archetype_details/template_id/value = $template_id \
AND v/uid/value MATCHES ";

/// Every version of a composition of one template one CONTRIBUTION committed
/// that is no draft and not inactive, in whichever EHR.
const BY_CONTRIBUTION: &str = "SELECT e/ehr_id/value, v/uid/value AS version_uid, v/contribution/id/value, \
v/commit_audit/time_committed/value, v/commit_audit/system_id, c \
FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c \
WHERE v/contribution/id/value = $contribution AND c/archetype_details/template_id/value = $template_id \
AND v/lifecycle_state/defining_code/code_string != '553' \
AND v/lifecycle_state/defining_code/code_string != '801' \
AND v/lifecycle_state/defining_code/code_string != '800' \
ORDER BY v/uid/value";

/// The position of the lifecycle state in a row of [`BY_EHR`].
const STATE: usize = 6;

/// How many versions one query names.
// NOTE: no specification governs this: our own design; a bound keeps one `MATCHES` list of a size
// every CDR takes.
const NAMED: usize = 100;

/// The rows one page of a listing asks for.
const PAGE: u32 = 50;

/// One listed document composition.
#[derive(Debug, Clone)]
pub(super) struct Listed {
    /// The program of the Composition context.
    pub(super) program: Loaded,
    /// The EHR the composition is in.
    pub(super) ehr_id: EhrId,
    /// The composition version.
    pub(super) version: ObjectVersionId,
    /// The CONTRIBUTION that committed the version.
    pub(super) contribution: String,
    /// When the version was committed, a FHIR `dateTime`.
    pub(super) committed: String,
    /// The system that committed the version.
    pub(super) system_id: String,
    /// The composition, canonical.
    pub(super) composition: CanonicalComposition,
    /// The logical id of its Composition.
    pub(super) id: FhirResourceId,
    /// What the identity map binds to the id.
    pub(super) binding: CompositionBinding,
}

/// Returns the program of each template a Composition context maps, the
/// first context by name where two map one template.
fn document_programs(facade: &Facade) -> BTreeMap<String, Loaded> {
    let mut programs = BTreeMap::new();
    for loaded in facade.programs().loaded() {
        if loaded.program().resource().as_str() == COMPOSITION {
            programs
                .entry(loaded.index().template_id().to_owned())
                .or_insert_with(|| loaded.clone());
        }
    }
    programs
}

/// Returns the document compositions the EHR `ehr_id` holds, template by
/// template, each bound to its Composition's logical id: the version given,
/// the finished one below a draft among them. `left_out` gains the word of the
/// drafts with none.
///
/// # Errors
///
/// The refusal a CDR answer or an identity-store failure renders as, and
/// the `502` of a row this server cannot read.
pub(super) async fn in_ehr(
    facade: &Facade,
    client: &CdrClient,
    ehr_id: &EhrId,
    left_out: &mut Vec<String>,
) -> Result<Vec<Listed>, Refusal> {
    let mut listed = Vec::new();
    let (mut unfinished, mut inactive): (usize, usize) = (0, 0);
    for (template_id, program) in document_programs(facade) {
        let scope = |mut parameters: BTreeMap<String, serde_json::Value>| {
            for (name, value) in [("ehr_id", ehr_id.as_str()), ("template_id", &template_id)] {
                parameters.insert(
                    String::from(name),
                    serde_json::Value::String(value.to_owned()),
                );
            }
            parameters
        };
        let reader = Lister {
            facade,
            client,
            program: &program,
        };
        let rows = reader
            .rows(BY_EHR.to_owned(), scope(BTreeMap::new()))
            .await?;
        let mut drafts = Vec::new();
        for (position, row) in rows.iter().enumerate() {
            let state = row
                .get(STATE)
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| malformed(position, "version_state"))?;
            match VersionLifecycleState::from_code(state).filter(|state| is_withheld(*state)) {
                Some(VersionLifecycleState::Inactive) => inactive = inactive.saturating_add(1),
                Some(_) => drafts.push(version_of(row, position)?),
                None => listed.push(reader.read(row, position).await?),
            }
        }
        let below = finished_below(client, &drafts)
            .await
            .map_err(draft::refusal)?;
        unfinished = unfinished.saturating_add(drafts.len().saturating_sub(below.len()));
        let finished: Vec<String> = below
            .into_values()
            .map(|version| version.value().to_owned())
            .collect();
        for named in finished.chunks(NAMED) {
            let (list, parameters) = bound("version", named);
            let query = format!("{BY_VERSION}{list} ORDER BY v/uid/value");
            listed.extend(reader.every(query, scope(parameters)).await?);
        }
    }
    if unfinished > 0 {
        left_out.push(format!(
            "{unfinished} documents are not given: each is a draft its author has not finished (openEHR VERSION.lifecycle_state), with no finished version below it"
        ));
    }
    if inactive > 0 {
        left_out.push(format!(
            "{inactive} documents are not given: each is marked as no longer valid for use (openEHR VERSION.lifecycle_state inactive). One can still hold something true, so look in the record itself"
        ));
    }
    Ok(listed)
}

/// Returns the document compositions the CONTRIBUTION `contribution`
/// committed whose version there is the one given out.
///
/// # Errors
///
/// As [`in_ehr`].
pub(super) async fn of_contribution(
    facade: &Facade,
    client: &CdrClient,
    contribution: &str,
) -> Result<Vec<Listed>, Refusal> {
    let mut listed = Vec::new();
    for (template_id, program) in document_programs(facade) {
        let reader = Lister {
            facade,
            client,
            program: &program,
        };
        let parameters = [
            ("contribution", contribution),
            ("template_id", &template_id),
        ]
        .map(|(name, value)| {
            (
                String::from(name),
                serde_json::Value::String(value.to_owned()),
            )
        })
        .into();
        for one in reader.every(BY_CONTRIBUTION.to_owned(), parameters).await? {
            let given = client
                .given_version(&one.ehr_id, &one.version.versioned_object_id())
                .await
                .map_err(draft::refusal)?;
            if matches!(given, Given::Version { stored, .. } if stored.uid == one.version) {
                listed.push(one);
            }
        }
    }
    Ok(listed)
}

/// What the documents of one template are read with.
struct Lister<'a> {
    /// The facade.
    facade: &'a Facade,
    /// The caller's client of the CDR.
    client: &'a CdrClient,
    /// The program of the template's Composition context.
    program: &'a Loaded,
}

impl Lister<'_> {
    /// Returns the documents the rows of `query` name.
    async fn every(
        &self,
        query: String,
        parameters: BTreeMap<String, serde_json::Value>,
    ) -> Result<Vec<Listed>, Refusal> {
        let rows = self.rows(query, parameters).await?;
        let mut listed = Vec::with_capacity(rows.len());
        for (position, row) in rows.iter().enumerate() {
            listed.push(self.read(row, position).await?);
        }
        Ok(listed)
    }

    /// Returns every row of `query`.
    async fn rows(
        &self,
        query: String,
        parameters: BTreeMap<String, serde_json::Value>,
    ) -> Result<Vec<ResultSetRow>, Refusal> {
        let page = PageSize::new(PAGE).map_err(|error| super::internal(error.to_string()))?;
        let keyset = crate::aql::keyset_of("MHD listing query", &query)
            .map_err(|error| super::internal(error.to_string()))?;
        let request = AdhocQueryExecute {
            q: query,
            offset: None,
            fetch: None,
            query_parameters: Some(parameters),
            additional_properties: BTreeMap::new(),
        };
        crate::facade::handlers::search::every_row(self.client, request, &keyset, page).await
    }

    /// Reads one row and binds its composition.
    async fn read(&self, row: &ResultSetRow, position: usize) -> Result<Listed, Refusal> {
        let Self {
            facade,
            client,
            program,
        } = *self;
        let text = |column: usize, name: &str| {
            row.get(column)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| malformed(position, name))
        };
        let ehr_id =
            EhrId::new(&text(0, "ehr_id")?).map_err(|_bad| malformed(position, "ehr_id"))?;
        let version = version_of(row, position)?;
        let contribution = text(2, "contribution")?;
        let committed = text(3, "time_committed")?;
        let system_id = text(4, "system_id")?;
        let composition = row
            .get(5)
            .and_then(|value| serde_json::to_string(value).ok())
            .and_then(|value| openehr_its::json::from_canonical_json::<Composition>(&value).ok())
            .ok_or_else(|| malformed(position, "composition"))?;
        let composition = crate::facade::handlers::read::version::canonical(
            &ehr_id,
            &composition,
            program.index(),
        )?;
        let (id, binding) = facade
            .ingest(client.clone())
            .bind(program, COMPOSITION, &ehr_id, &version, &composition)
            .await?;
        Ok(Listed {
            program: program.clone(),
            ehr_id,
            version,
            contribution,
            committed,
            system_id,
            composition,
            id,
            binding,
        })
    }
}

/// Returns the version `row` names.
fn version_of(row: &ResultSetRow, position: usize) -> Result<ObjectVersionId, Refusal> {
    row.get(1)
        .and_then(serde_json::Value::as_str)
        .and_then(|uid| ObjectVersionId::new(uid).ok())
        .ok_or_else(|| malformed(position, "version uid"))
}

/// Returns the `502` a row the bridge cannot read answers; the row is
/// clinical content, so the refusal names the column alone.
fn malformed(position: usize, column: &str) -> Refusal {
    refuse(&status::Answer::new(
        status::UPSTREAM,
        format!(
            "the CDR answered row {position} of the document listing with no readable {column}"
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::{BY_CONTRIBUTION, BY_EHR, STATE};

    #[test]
    fn a_listing_of_a_contribution_leaves_every_draft_out() {
        for state in crate::cdr::drafts::WITHHELD {
            let clause = format!("code_string != '{}'", state.code());
            assert!(BY_CONTRIBUTION.contains(&clause), "{BY_CONTRIBUTION}");
        }
    }

    #[test]
    fn a_listing_of_an_ehr_says_the_state_of_each_row() {
        let parsed = openehr_query::parser::parse_str(BY_EHR).expect("the query parses");
        let state = parsed.select.columns.get(STATE).expect("the last column");
        assert_eq!(Some("version_state"), state.alias.as_deref());
        assert_eq!(STATE + 1, parsed.select.columns.len());
    }

    #[test]
    fn both_listing_queries_page_past_the_last_version_uid() {
        for query in [BY_EHR, BY_CONTRIBUTION] {
            let keyset = crate::aql::keyset_of("MHD listing query", query).expect(query);
            let keys: Vec<(&str, usize)> = keyset
                .keys
                .iter()
                .map(|key| (key.alias.as_str(), key.column))
                .collect();
            assert_eq!(vec![("version_uid", 1)], keys, "{query}");
        }
    }
}
