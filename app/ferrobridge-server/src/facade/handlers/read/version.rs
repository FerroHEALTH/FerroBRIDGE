// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The composition versions a read takes from the CDR: the one given out, the
//! one an `ETag` or an update names, and the canonical form each is read in.

#![expect(
    clippy::disallowed_types,
    reason = "the FHIR facade reads and writes FHIR resources as JSON at its wire"
)]

use crate::cdr::CdrClient;
use crate::cdr::drafts::Given;
use crate::cdr::drafts::is_draft;
use crate::cdr::held::Held;
use crate::cdr::held::Stored;
use crate::cdr::ids::EhrId;
use crate::cdr::ids::entity_tag;
use crate::cdr::versions::reads;
use crate::facade::Facade;
use crate::facade::draft;
use crate::facade::handlers::Refusal;
use crate::facade::handlers::write;
use crate::facade::ingest::Refused;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::reply;
use crate::facade::status;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_base::v1_3::base_types::identification::version_tree_id::VersionTreeId;
use openehr_its::rest::client::ErrorBody;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_rm::v1_2::composition::composition::Composition;

/// Returns the `410` of a composition the CDR reports deleted.
fn reported_deleted() -> Refusal {
    write::refuse(&status::Answer::new(
        status::GONE,
        String::from("the CDR reports this composition deleted"),
    ))
}

/// Returns the `404` of a composition or a version the CDR does not know.
fn unknown(body: &ErrorBody) -> Refusal {
    write::refuse(&status::Answer::new(
        status::NOT_FOUND,
        crate::cdr::error::diagnostics(StatusCode::NOT_FOUND, body),
    ))
}

/// Returns the version of one composition a read gives: its latest, or the
/// finished one below a draft ([`crate::cdr::drafts`]), and whether it is the
/// latter.
///
/// # Errors
///
/// A `410` for a composition the CDR reports deleted, a `404` for one it does
/// not know, and every client failure through the status table.
pub(super) async fn given(
    client: &CdrClient,
    ehr_id: &EhrId,
    container: &HierObjectId,
) -> Result<(Stored, bool), Refusal> {
    match client
        .given_version(ehr_id, container)
        .await
        .map_err(draft::refusal)?
    {
        Given::Version { stored, draft } => {
            if let Some(over) = &draft {
                tracing::info!(
                    draft = over.value(),
                    given = stored.uid.value(),
                    "a draft stands over the finished version; the finished version is given"
                );
            }
            Ok((*stored, draft.is_some()))
        }
        Given::Deleted => Err(reported_deleted()),
        Given::Unknown(body) => Err(unknown(&body)),
    }
}

/// Returns the canonical form of one composition the CDR served from the EHR
/// `ehr_id`, which the access the request makes reached.
pub(crate) fn canonical(
    facade: &Facade,
    ehr_id: &EhrId,
    composition: &Composition,
    template_id: &str,
) -> Result<CanonicalComposition, Refused> {
    crate::cdr::reach::touched(
        crate::cdr::reach::Touch::Read,
        Some(ehr_id),
        crate::cdr::reach::composition(composition, Some(template_id)),
    );
    let text = openehr_its::json::to_canonical_json(composition);
    let value = text.parse::<serde_json::Value>().map_err(|error| {
        Refused::new(
            StatusCode::BAD_GATEWAY,
            Issue::error(IssueType::Exception).diagnosing(format!(
                "the composition the CDR served could not be read back: {error}"
            )),
        )
    })?;
    let generation = facade
        .programs()
        .loaded()
        .iter()
        .find(|entry| reads(entry.index().template_id(), template_id))
        .map_or(openehr_mapping_core::template::Generation::Adl14, |entry| {
            entry.index().generation()
        });
    Ok(CanonicalComposition::new(value, template_id, generation))
}

/// Reads the latest version of the composition `container` holds, which an
/// update follows.
///
/// # Errors
///
/// A `409` for a draft, which an update would complete, and what [`stored`]
/// answers.
pub(crate) async fn latest(
    client: &CdrClient,
    ehr_id: &EhrId,
    container: &HierObjectId,
) -> Result<(ObjectVersionId, Composition), Refusal> {
    let Stored {
        uid,
        state,
        composition,
        ..
    } = stored(client, ehr_id, container, None).await?;
    if is_draft(state) {
        return Err(draft::being_written().into());
    }
    Ok((uid, composition))
}

/// Reads the version `version` of the composition `container` holds, or its
/// latest version when none is named, whatever its state.
///
/// # Errors
///
/// A `410` for a version the CDR reports deleted, a `404` for one it does not
/// know, and every client failure through the status table.
pub(super) async fn stored(
    client: &CdrClient,
    ehr_id: &EhrId,
    container: &HierObjectId,
    version: Option<&ObjectVersionId>,
) -> Result<Stored, Refusal> {
    match client
        .composition_version(ehr_id, container, version)
        .await
        .map_err(|error| write::refuse(&status::of_client_error(&error)))?
    {
        Held::Extant(stored) => Ok(*stored),
        Held::Deleted => Err(reported_deleted()),
        Held::Unknown(body) => Err(unknown(&body)),
    }
}

/// Reads the composition version an update follows, which the CDR must hold.
///
/// A version the CDR does not hold is no version the write can follow, so it
/// is `412` as a stale `If-Match` is
/// (<https://hl7.org/fhir/R4/http.html#concurrency>).
///
/// # Errors
///
/// A `412` for a version the CDR does not hold, a `410` for one it reports
/// deleted, a `409` for a draft, and every client failure through the status
/// table.
pub(crate) async fn followed_version(
    client: &CdrClient,
    ehr_id: &EhrId,
    version: &ObjectVersionId,
) -> Result<Composition, Refusal> {
    match client
        .composition_version(ehr_id, &version.versioned_object_id(), Some(version))
        .await
        .map_err(|error| write::refuse(&status::of_client_error(&error)))?
    {
        Held::Extant(stored) if is_draft(stored.state) => Err(draft::being_written().into()),
        Held::Extant(stored) => Ok(stored.composition),
        Held::Deleted => Err(reported_deleted()),
        Held::Unknown(body) => Err(write::refuse(&status::Answer::new(
            status::PRECONDITION_FAILED,
            format!(
                "If-Match names version {}, which the CDR does not hold: {}",
                version.value(),
                crate::cdr::error::diagnostics(StatusCode::NOT_FOUND, &body)
            ),
        ))),
    }
}

/// Returns the openEHR version an `If-Match` names, checked against the latest
/// version `container` holds, with that version's composition when the check
/// read it.
///
/// R4 sends the `versionId` as a weak entity tag ("`If-Match: W/"2"`",
/// <https://hl7.org/fhir/R4/http.html#concurrency>), and ITS-REST takes the
/// whole `OBJECT_VERSION_ID`. A version tree id (`W/"N"`, `"N"` or `N`) that
/// names the latest version completes to it, as vread completes its `[vid]`;
/// one that names any other version is `412` carrying the current `ETag`. The
/// CDR's own `uid::system::N` of `container` passes through for the CDR to
/// check, and one of another container is `412`.
///
/// # Errors
///
/// A `400` for a value that names no version at all, a `412` for a stale or
/// foreign version, and the refusal the read of the latest version answers.
pub(crate) async fn version_of_etag(
    client: &CdrClient,
    ehr_id: &EhrId,
    container: &HierObjectId,
    value: &str,
) -> Result<(ObjectVersionId, Option<Composition>), Refusal> {
    let bare = entity_tag(value);
    if let Ok(full) = ObjectVersionId::new(bare.as_ref()) {
        if full.object_id_str() != container.value() {
            return Err(write::refuse(&status::Answer::new(
                status::PRECONDITION_FAILED,
                format!(
                    "If-Match carries `{bare}`, a version of another composition than {}",
                    container.value()
                ),
            )));
        }
        return Ok((full, None));
    }
    // NOTE: a parse failure IS the answer here: a value that is no
    // OBJECT_VERSION_ID is the R4 spelling, which names the version tree id
    // alone (<https://hl7.org/fhir/R4/http.html#concurrency>).
    let tree = VersionTreeId::new(bare.as_ref()).map_err(|error| {
        reply::refusal(
            StatusCode::BAD_REQUEST,
            Issue::error(IssueType::Invalid).diagnosing(format!(
                "If-Match carries `{bare}`, which is neither a versionId nor an openEHR version id: {}",
                ferrohealth_server::run::chain(&error)
            )),
        )
    })?;
    let (current, composition) = latest(client, ehr_id, container).await?;
    let current_tree = current.version_tree_id();
    if current_tree.value() == tree.value() {
        return Ok((current, Some(composition)));
    }
    Err(write::refuse(
        &status::Answer::new(
            status::PRECONDITION_FAILED,
            format!(
                "If-Match names version {}, and the current version is {}",
                tree.value(),
                current_tree.value()
            ),
        )
        .with_entity_tag(current_tree.value()),
    ))
}
