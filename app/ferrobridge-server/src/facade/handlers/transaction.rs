// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `POST [base]`: a `transaction` Bundle, all or nothing, or a `batch`
//! Bundle, which [`super::batch`] answers entry by entry.
//!
//! A transaction Bundle that cannot be mapped in full is refused with one
//! `OperationOutcome` naming every failing entry and nothing is committed
//! (the refusal shape is our own design). So every entry is mapped first, and only a
//! Bundle that mapped in full reaches the CDR, as one CONTRIBUTION, which is
//! what makes the commit itself atomic (`ehr-codegen.openapi.yaml`,
//! `contribution_create`). The mapping and the commit are
//! [`crate::facade::ingest`]'s, run with [`UnmappedEntries::Refuse`] so an
//! entry no program maps refuses the Bundle. A committed Bundle answers a
//! `transaction-response` Bundle naming each entry's resource id and version.
//! Each entry is the interaction its `request` names ([`entry_plan`]): a
//! `POST` creates, ignoring the resource `id` and `meta.versionId`
//! (<https://hl7.org/fhir/R4/http.html#transaction>, §3.1.0.11.2), unless its
//! `request.ifNoneExist` finds one resource, which it answers `200 OK`
//! (§3.1.0.8.1); a `PUT` updates the resource its `request.url` names, a later
//! version of that composition inside the same CONTRIBUTION (§3.1.0.4,
//! §3.1.0.4.3); and a `GET` is answered once the writes committed, as
//! §3.1.0.11.2 orders it.

use ferrohealth_smart::resource::Access;
use ferrohealth_smart::scope::Permission;
use fhir_types::codec::Json as _;
use fhir_types::codec::Value;
use fhir_types::r4::bundle::Bundle;
use fhir_types::r4::bundle::BundleEntry;
use fhir_types::r4::bundle::BundleEntryResponse;
use fhir_types::r4::resource::Resource;
use fhirconnect::engine::kept::labels;
use fhirconnect::operations::issues;
use http::StatusCode;

use crate::facade::Facade;
use crate::facade::commit::Change;
use crate::facade::compartment;
use crate::facade::context::Context;
use crate::facade::handlers::Body;
use crate::facade::handlers::entry_plan;
use crate::facade::handlers::read;
use crate::facade::ingest::Committed;
use crate::facade::ingest::Delivery;
use crate::facade::ingest::EntryOutcome;
use crate::facade::ingest::Ingested;
use crate::facade::ingest::Provenance;
use crate::facade::ingest::UnmappedEntries;
use crate::facade::ingest::Written;
use crate::facade::ingest::whose::patients_in;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::reply;
use crate::facade::reply::Refusal;
use crate::facade::request::Inbound;
use crate::identity::FhirResourceId;

/// The `Bundle.type` this route commits.
const TRANSACTION: &str = "transaction";

/// The `Bundle.type` [`super::batch`] answers.
const BATCH: &str = "batch";

/// The `Bundle.type` of a document, which this route does not take.
const DOCUMENT: &str = "document";

/// The `Bundle.type` a committed transaction answers with.
const RESPONSE: &str = "transaction-response";

/// `POST [base]`.
pub(crate) async fn transaction(
    cx: Context<'_>,
    body: &[u8],
) -> Result<axum::response::Response, Refusal> {
    crate::facade::handlers::guard(cx.headers, cx.uri, Body::Present)?;
    let bundle = read::parse(body, "Bundle")?;
    let kind = bundle
        .document()
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if commits(bundle.document()) {
        unlabelled(bundle.document())?;
    }
    if kind == BATCH {
        return Box::pin(super::batch::batch(
            cx.facade,
            cx.access,
            cx.headers,
            bundle.document(),
        ))
        .await;
    }
    if kind != TRANSACTION {
        return Err(not_taken(kind));
    }
    let client = cx.facade.client_for(cx.headers, cx.access).await?;
    let composer = if commits(bundle.document()) {
        crate::facade::composer::of(cx.access, &client)?
    } else {
        None
    };
    admit_entries(cx.facade, cx.access, &client, bundle.document()).await?;
    let resolved =
        crate::facade::references::resolve_bundle(cx.facade, &client, bundle.document()).await;
    let bundled = fhirconnect::engine::seam::BundleReferences::new(
        crate::facade::references::entries_of(bundle.document()),
        &resolved,
    );
    let base_url = &cx.facade.settings().base_url;
    let plan = entry_plan::plan((cx.facade, &client), bundle.document()).await?;
    let entries = bundle
        .document()
        .get("entry")
        .and_then(Value::as_array)
        .unwrap_or_default();
    let passed_over = plan.passed_over();
    let mut response = if passed_over.len() == entries.len() {
        Bundle {
            r#type: RESPONSE.into(),
            ..Bundle::default()
        }
    } else {
        let ingest = crate::facade::handlers::write::ingest_for(
            cx.facade, cx.access, client, composer, &bundled,
        )
        .with_matched(passed_over)
        .with_updates(plan.updates);
        let resources = entries.iter().filter_map(|entry| entry.get("resource"));
        ingest.about_the_holder(&patients_in(resources)).await?;
        let ingested = ingest
            .ingest_bundle(
                bundle.document(),
                UnmappedEntries::Refuse,
                &Provenance::EachResource,
            )
            .await?;
        response_bundle(cx.facade, &ingested).await?
    };
    let mut answered: Vec<(usize, BundleEntry)> = plan
        .matched
        .iter()
        .map(|found| (found.position, entry_plan::matched_entry(base_url, found)))
        .collect();
    for position in plan.reads {
        let Some(entry) = entries.get(position) else {
            continue;
        };
        let read =
            super::batch::answer_read(cx.facade, cx.access, cx.headers, (entry, position)).await;
        answered.push((position, read));
    }
    answered.sort_by_key(|(position, _)| *position);
    for (position, entry) in answered {
        let at = position.min(response.entry.len());
        response.entry.insert(at, entry);
    }
    let body = response.to_json().map_err(|error| {
        reply::refusal(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception).diagnosing(format!(
                "the transaction-response Bundle could not be encoded: {error}"
            )),
        )
    })?;
    Ok(reply::resource(StatusCode::OK, &body, &[]))
}

/// Refuses a Bundle of the type `kind`, and says where a document goes.
// NOTE: no specification governs this: our own design; a client may expect a document at the base
// (R4 documents.html), and nothing here stores one.
fn not_taken(kind: &str) -> Refusal {
    let instead = if kind == DOCUMENT {
        "; $toopenehr turns a document into a composition, which you commit"
    } else {
        ""
    };
    reply::refusal(
        StatusCode::UNPROCESSABLE_ENTITY,
        Issue::error(IssueType::NotSupported)
            .diagnosing(format!(
                "Bundle.type is `{kind}`; this route answers a transaction or a batch Bundle{instead}"
            ))
            .at("Bundle.type"),
    )
}

/// Checks that `bundle` itself has no security label that restricts it.
///
/// A label of a Bundle is about everything in it
/// (<https://hl7.org/fhir/R4/security-labels.html>), and each entry is stored
/// without it, so it refuses the write as a label of the resource does
/// ([`labels`]).
fn unlabelled(bundle: &Value) -> Result<(), Refusal> {
    let mut labels = labels::of(bundle).into_iter();
    let Some(label) = labels.find(labels::Label::restricts) else {
        return Ok(());
    };
    Err(reply::refusal(
        StatusCode::UNPROCESSABLE_ENTITY,
        Issue::error(IssueType::NotSupported)
            .diagnosing(format!(
                "the record has no place for the security label `{}`, so every resource of the Bundle would read as one nobody restricted, and nothing is stored",
                label.path()
            ))
            .at(label.path()),
    ))
}

/// Checks every entry of `bundle` against `access`, before anything is
/// mapped or committed.
///
/// A transaction "SHALL be processed as a single unit" and fails whole when
/// any entry fails (<https://hl7.org/fhir/R4/http.html#transaction>), so one
/// entry the token does not cover refuses the Bundle with the guard's `403`,
/// which names neither the entry nor the scope. Each entry needs the
/// permission of the method its `request` names, `create` for a `POST` and a
/// request-less entry, and a `patient/` grant reaches only an entry whose
/// subject is the patient in the launch context.
async fn admit_entries(
    facade: &Facade,
    access: &Access,
    client: &crate::cdr::CdrClient,
    bundle: &Value,
) -> Result<(), Refusal> {
    let patients = facade.patients(client, access);
    let entries = bundle
        .get("entry")
        .and_then(Value::as_array)
        .unwrap_or_default();
    for entry in entries {
        let method = entry
            .get("request")
            .and_then(|request| request.get("method"))
            .and_then(Value::as_str)
            .unwrap_or("POST");
        let permission = match method {
            "GET" | "HEAD" => Permission::Read,
            "PUT" | "PATCH" => Permission::Update,
            "DELETE" => Permission::Delete,
            _ => Permission::Create,
        };
        // NOTE: an entry with no readable resource refuses the whole Bundle
        // in the mapping and commits nothing (R4 http.html#transaction), so it
        // is legitimately skipped here rather than authorised.
        let Some(Ok(inbound)) = entry
            .get("resource")
            .map(|resource| Inbound::of(resource.clone(), ""))
        else {
            continue;
        };
        compartment::admit_inbound((facade, access), &patients, permission, &inbound).await?;
    }
    Ok(())
}

/// Returns whether `bundle` has an entry that writes a resource: a `POST`,
/// `PUT` or `PATCH`, or an entry naming no request, which [`admit_entries`]
/// admits as a create.
fn commits(bundle: &Value) -> bool {
    bundle
        .get("entry")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .any(|entry| {
            !matches!(
                entry
                    .get("request")
                    .and_then(|request| request.get("method"))
                    .and_then(Value::as_str),
                Some("GET" | "HEAD" | "DELETE")
            )
        })
}

/// Returns the `transaction-response` Bundle of one ingested transaction.
///
/// "the server SHALL return a Bundle with type set to … `transaction-response`
/// that contains one entry for each entry in the request, in the same order",
/// each with a `response` carrying the status, `location` and `ETag`
/// (<https://hl7.org/fhir/R4/http.html#transaction-response>). The location and
/// the tag are the ones a single create answers. An entry this delivery
/// committed as a first version answers `201 Created`; one it committed as a
/// later version of a known resource (a `PUT` entry) answers `200 OK`, and so
/// does one an earlier delivery of a message consumed. An entry
/// another entry's mapping consumed through a `slotContext` is content of that
/// entry's composition (`engine/bundles.adoc`, §Resources consumed by a
/// sub-context), so it answers `200 OK` with no location of its own: no
/// specification governs this: our own design.
async fn response_bundle(facade: &Facade, ingested: &Ingested) -> Result<Bundle, Refusal> {
    let base = facade.settings().base_url.trim_end_matches('/');
    let mut answered = Vec::with_capacity(ingested.entries().len());
    for outcome in ingested.entries() {
        match outcome {
            EntryOutcome::Committed(entry) => {
                let id = read_by(facade, ingested, entry).await?;
                answered.push(committed_entry(base, entry, id.as_ref()));
            }
            EntryOutcome::Consumed(_) => answered.push(BundleEntry {
                response: Some(BundleEntryResponse {
                    status: "200 OK".into(),
                    ..BundleEntryResponse::default()
                }),
                ..BundleEntry::default()
            }),
            EntryOutcome::Skipped(_) => {}
        }
    }
    Ok(Bundle {
        r#type: RESPONSE.into(),
        entry: answered,
        ..Bundle::default()
    })
}

/// Returns the id `entry` is read by: that of the first resource of an entry
/// that gives several, as a create alone answers, and `None` when that one
/// cannot be told.
async fn read_by(
    facade: &Facade,
    ingested: &Ingested,
    entry: &Committed,
) -> Result<Option<FhirResourceId>, Refusal> {
    let Some(several) = entry.several.as_deref() else {
        return Ok(Some(entry.id.clone()));
    };
    let programs = facade.programs();
    let program = programs
        .loaded()
        .iter()
        .find(|loaded| loaded.program().context().as_str() == several.context);
    let Some(program) = program else {
        return Ok(None);
    };
    let written = Written {
        id: entry.id.clone(),
        ehr_id: ingested.ehr_id().clone(),
        version: entry.version.clone(),
        composition: several.composition.clone(),
        entry: Some(several.entry.clone()),
        delivery: Delivery::Committed,
        losses: Vec::new(),
    };
    let shown = super::write::shown(facade, program, &written).await?;
    Ok(shown.map(|(id, _)| id))
}

/// Returns the response entry of one committed entry, read by `id`. One with no
/// such id carries no location, which would otherwise answer `404`.
///
/// The losses the entry's mapping declared travel in `response.outcome`, "an
/// `OperationOutcome` containing hints and warnings produced as part of
/// processing this entry in a batch or transaction"
/// (<https://hl7.org/fhir/R4/bundle-definitions.html#Bundle.entry.response.outcome>),
/// one issue per loss as the FHIRconnect operations render them.
fn committed_entry(base: &str, entry: &Committed, id: Option<&FhirResourceId>) -> BundleEntry {
    BundleEntry {
        response: Some(BundleEntryResponse {
            status: match entry.change {
                Some(Change::Creation) => "201 Created",
                Some(Change::Modification | Change::Amendment) | None => "200 OK",
                Some(Change::Deleted) => "204 No Content",
            }
            .into(),
            location: id.map(|id| {
                format!(
                    "{base}/{}/{id}/_history/{}",
                    entry.resource_type,
                    entry.version.version_tree_id().value()
                )
                .into()
            }),
            etag: Some(format!("W/\"{}\"", entry.version.version_tree_id().value()).into()),
            outcome: issues::of_warnings(&entry.losses)
                .map(|reported| Resource::OperationOutcome(Box::new(reported))),
            ..BundleEntryResponse::default()
        }),
        ..BundleEntry::default()
    }
}

#[cfg(test)]
mod tests {
    use super::{BATCH, TRANSACTION};

    #[test]
    fn the_two_bundle_types_this_route_distinguishes_are_the_r4_codes() {
        assert_eq!("transaction", TRANSACTION);
        assert_eq!("batch", BATCH);
    }
}
