// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Each interaction on one resource type, as its route and a batch entry run it.
//!
//! "In the case of a batch each entry is treated as if an individual
//! interaction or operation" (<https://hl7.org/fhir/R4/http.html#transaction>,
//! §3.1.0.11), so what serves a type is chosen here once for both: an access
//! directive, a resource the facade keeps itself, a party, or a resource of a health
//! record.

use axum::response::Response;
use ferrohealth_smart::resource::Compartment;
use ferrohealth_smart::scope::Permission;

use crate::facade::app_state;
use crate::facade::compartment;
use crate::facade::consent;
use crate::facade::context::Context;
use crate::facade::endpoint;
use crate::facade::launch_task;
use crate::facade::media;
use crate::facade::mhd;
use crate::facade::owned;
use crate::facade::party;
use crate::facade::programs::Loaded;
use crate::facade::programs::Programs;
use crate::facade::reply::Refusal;

use super::not_supported;
use super::read;
use super::search;
use super::write;

/// Answers a `Consent` search, its parameters in the query and in `form`, a
/// `POST _search` body, when it reaches the access directives
/// ([`consent::lanes`]); `None` for one the mapped search answers alone.
pub(super) async fn consent_search(cx: Context<'_>, form: Option<&[u8]>) -> Option<Response> {
    let mut pairs = media::query_pairs(cx.uri.query().unwrap_or_default().as_bytes());
    if let Some(body) = form {
        if let Err(refusal) = search::form::check_form(cx.headers) {
            return Some(refusal.into_response());
        }
        pairs.extend(media::query_pairs(body));
    }
    let lanes = consent::lanes(cx.facade, &pairs);
    if lanes == consent::Lanes::Mapped {
        return None;
    }
    Some(
        consent::fhir::search(cx, &pairs, lanes)
            .await
            .unwrap_or_else(Refusal::into_response),
    )
}

/// The create interaction behind its route and a batch entry: an access directive,
/// a party, or a resource of a health record.
pub(super) async fn create(
    cx: Context<'_>,
    resource_type: &str,
    body: &[u8],
) -> Result<Response, Refusal> {
    if app_state::serves(cx.facade, resource_type) {
        return app_state::interactions::create(cx, body).await;
    }
    if launch_task::serves(cx.facade, resource_type) {
        return launch_task::interactions::create(cx, body).await;
    }
    if resource_type == consent::CONSENT && consent::directs_access(cx.facade, body) {
        return consent::fhir::create(cx, body).await;
    }
    if let Some(loaded) = cx.facade.programs().party(resource_type) {
        cx.facade.programs().ready(loaded)?;
        return party::write::create(party::Call::new(cx, loaded), resource_type, body).await;
    }
    write::create(cx, resource_type, body).await
}

/// The search interaction behind its `GET` route and a batch entry.
pub(super) async fn searched(cx: Context<'_>, resource_type: &str) -> Result<Response, Refusal> {
    if app_state::serves(cx.facade, resource_type) {
        return owned::answer::search(cx, app_state::interactions::searched, &[]).await;
    }
    if launch_task::serves(cx.facade, resource_type) {
        return owned::answer::search(cx, launch_task::interactions::searched, &[]).await;
    }
    if resource_type == consent::CONSENT
        && let Some(answer) = consent_search(cx, None).await
    {
        return Ok(answer);
    }
    if resource_type == endpoint::ENDPOINT && cx.facade.endpoints().is_some() {
        return endpoint::search(cx, &[]);
    }
    if mhd::serves(cx.facade, resource_type) {
        return mhd::search(cx, resource_type, &[]).await;
    }
    search::search_get(cx, resource_type).await
}

/// The read interaction behind its route and a batch entry: the compartment
/// check, then the read.
pub(super) async fn read(
    cx: Context<'_>,
    (resource_type, id): (&str, &str),
) -> Result<Response, Refusal> {
    if launch_task::serves(cx.facade, resource_type) {
        return launch_task::interactions::read(cx, id).await;
    }
    if resource_type == consent::CONSENT && consent::reads_access(cx.facade, id) {
        return consent::fhir::read(cx, id).await;
    }
    if resource_type == endpoint::ENDPOINT && cx.facade.endpoints().is_some() {
        return endpoint::read(cx, id);
    }
    if mhd::serves(cx.facade, resource_type) {
        return mhd::read(cx, (resource_type, id)).await;
    }
    if let Some(loaded) = cx.facade.programs().party(resource_type) {
        cx.facade.programs().ready(loaded)?;
        return party::read::get(
            party::Call::new(cx, loaded),
            (resource_type, id),
            party::read::Get::Latest,
        )
        .await;
    }
    admit_existing(cx, Permission::Read, resource_type, id).await?;
    read::read(
        cx.facade,
        &cx.facade.client_for(cx.headers, cx.access).await?,
        resource_type,
        id,
        cx.headers,
        cx.uri,
    )
    .await
}

/// The vread interaction behind its route and a batch entry.
pub(super) async fn vread(
    cx: Context<'_>,
    (resource_type, id, vid): (&str, &str, &str),
) -> Result<Response, Refusal> {
    if let Some(loaded) = cx.facade.programs().party(resource_type) {
        cx.facade.programs().ready(loaded)?;
        return party::read::vread(party::Call::new(cx, loaded), (resource_type, id, vid)).await;
    }
    admit_existing(cx, Permission::Read, resource_type, id).await?;
    read::vread(
        cx.facade,
        &cx.facade.client_for(cx.headers, cx.access).await?,
        (resource_type, id, vid),
        cx.headers,
        cx.uri,
    )
    .await
}

/// The update interaction behind its route and a batch entry.
pub(super) async fn update(
    cx: Context<'_>,
    (resource_type, id): (&str, &str),
    body: &[u8],
) -> Result<Response, Refusal> {
    if app_state::serves(cx.facade, resource_type) {
        return app_state::interactions::update(cx, id, body).await;
    }
    if let Some(loaded) = cx.facade.programs().party(resource_type) {
        cx.facade.programs().ready(loaded)?;
        return party::write::update(party::Call::new(cx, loaded), (resource_type, id), body).await;
    }
    admit_existing(cx, Permission::Update, resource_type, id).await?;
    write::update(cx, (resource_type, id), body).await
}

/// Checks that `access` reaches the composition the identity map binds to
/// `resource_type`/`id`.
///
/// An id the map does not know passes, so the handler answers its `404` as
/// it does for any caller.
pub(super) async fn admit_existing(
    cx: Context<'_>,
    permission: Permission,
    resource_type: &str,
    id: &str,
) -> Result<(), Refusal> {
    let Ok(internal) = crate::identity::FhirResourceId::new(id) else {
        return Ok(());
    };
    let Some(binding) = read::binding(cx.facade, resource_type, &internal).await? else {
        return Ok(());
    };
    let ehr = binding
        .ehr(&internal)
        .map_err(|error| read::stored_identifier(&error))?;
    if matches!(
        cx.access.reach(permission, resource_type),
        Some(Compartment::Any)
    ) {
        return Ok(());
    }
    let client = cx.facade.client_for(cx.headers, cx.access).await?;
    compartment::admit_ehr(
        (cx.facade, cx.access),
        &cx.facade.patients(&client, cx.access),
        permission,
        resource_type,
        &ehr,
    )
    .await
}

/// The delete interaction behind its route and a batch entry: App State or a party,
/// the two the facade deletes.
pub(super) async fn delete(
    cx: Context<'_>,
    (resource_type, id): (&str, &str),
) -> Result<Response, Refusal> {
    if app_state::serves(cx.facade, resource_type) {
        return app_state::interactions::delete(cx, id).await;
    }
    let programs = cx.facade.programs();
    let loaded = party_only(&programs, resource_type)?;
    party::write::delete(party::Call::new(cx, loaded), (resource_type, id)).await
}

/// The instance history behind its route and a batch entry, which only a party has.
pub(super) async fn history(
    cx: Context<'_>,
    (resource_type, id): (&str, &str),
) -> Result<Response, Refusal> {
    let programs = cx.facade.programs();
    let loaded = party_only(&programs, resource_type)?;
    party::read::get(
        party::Call::new(cx, loaded),
        (resource_type, id),
        party::read::Get::History,
    )
    .await
}

/// Returns the party program of `resource_type`, for an interaction only a party
/// type serves.
///
/// A type no party program serves is `not-supported`, and a party program
/// loads only with `[cdr] demographic` on (no specification governs this: our
/// own design).
fn party_only<'p>(programs: &'p Programs, resource_type: &str) -> Result<&'p Loaded, Refusal> {
    let loaded = programs
        .party(resource_type)
        .ok_or_else(|| not_supported(resource_type))?;
    programs.ready(loaded)?;
    Ok(loaded)
}
