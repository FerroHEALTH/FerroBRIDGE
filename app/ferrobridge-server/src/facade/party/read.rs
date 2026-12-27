// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Read, vread and the instance history of a party resource.
//!
//! A read fetches the latest version of the party the id names; a vread
//! composes the `OBJECT_VERSION_ID` of the `[vid]` from the latest version's
//! object id and creating system (RM Common IM §`OBJECT_VERSION_ID`) and
//! fetches it; the history lists the `VERSIONED_PARTY` revision history,
//! newest first, and fetches each version
//! (<https://hl7.org/fhir/R4/http.html#history>). ITS-REST 1.1.0 Demographic
//! API, DEVELOPMENT.

use ferrohealth_smart::scope::Permission;
use fhir_types::codec::Object;
use fhir_types::codec::Value;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::generated::demographic::client::VersionedPartyRevisionHistoryOutcome;

use crate::cdr::Answered;
use crate::facade::Facade;
use crate::facade::handlers::Body;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::outcome::encoded;
use crate::facade::party;
use crate::facade::party::Call;
use crate::facade::party::Opened;
use crate::facade::party::not_given;
use crate::facade::party::not_given::Given;
use crate::facade::programs::Loaded;
use crate::facade::reply;
use crate::facade::reply::Header;
use crate::facade::reply::Refusal;
use crate::identity::subject::PATIENT;

/// What a `GET` on one party instance answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Get {
    /// `GET [base]/{type}/{id}`: the latest version.
    Latest,
    /// `GET [base]/{type}/{id}/_history`: a `history` Bundle, newest version
    /// first.
    History,
}

/// `GET` on one instance of a party type: its latest version or its history.
pub(crate) async fn get(
    call: Call<'_>,
    (resource_type, id): (&str, &str),
    get: Get,
) -> Result<axum::response::Response, Refusal> {
    let opened = call
        .open(Permission::Read, (resource_type, id), Body::Absent)
        .await?;
    match get {
        Get::Latest => {
            let held = opened.latest(resource_type).await?;
            let programs = call.cx.facade.programs();
            let accepted = party::accept(&programs, call.loaded, (resource_type, id), &held)?;
            let renders = call.cx.facade.renders();
            let mut resource = party::render(renders, &accepted).await?;
            if resource_type == PATIENT {
                party::replaced::named(&call.cx, id, &mut resource).await?;
            }
            Ok(answered(&resource, &held))
        }
        Get::History => history(call, &opened, (resource_type, id)).await,
    }
}

/// `GET [base]/{type}/{id}/_history/{vid}` of a party type.
///
/// A `[vid]` that is no version tree id is `404`.
pub(crate) async fn vread(
    call: Call<'_>,
    (resource_type, id, vid): (&str, &str, &str),
) -> Result<axum::response::Response, Refusal> {
    let uid = call.admit(Permission::Read, (resource_type, id), Body::Absent)?;
    let tree = crate::facade::handlers::read::version_tree(resource_type, id, vid)?;
    let opened = call.connect(uid).await?;
    let latest = opened.latest(resource_type).await?;
    let (demographic, class) = opened.party()?;
    let version = ObjectVersionId::compose(
        &latest.version.object_id(),
        &latest.version.creating_system_id(),
        &tree,
    );
    let held = party::get(demographic, class, resource_type, version.value()).await?;
    answer(call.cx.facade, call.loaded, (resource_type, id), &held).await
}

/// The `history` Bundle of the `opened` party, newest version first.
async fn history(
    call: Call<'_>,
    opened: &Opened,
    (resource_type, id): (&str, &str),
) -> Result<axum::response::Response, Refusal> {
    let (demographic, class) = opened.party()?;
    let Answered { outcome, upstream } = demographic
        .revision_history(opened.uid.value())
        .await
        .map_err(|error| party::client_refusal(&error))?;
    let VersionedPartyRevisionHistoryOutcome::Ok { body, .. } = outcome else {
        return Err(party::refused(&upstream).into());
    };
    let served = (call.cx.facade, call.loaded);
    let mut entries = Vec::new();
    let mut mapped = false;
    let mut unmapped = None;
    for item in body.items.iter().rev() {
        let version = &item.version_id;
        let address = format!(
            "{resource_type}/{id}/_history/{}",
            version.version_tree_id().value()
        );
        let given =
            not_given::given(served, (demographic, class), version.value(), &address).await?;
        match given {
            Given::Deleted => {}
            Given::Not(ref party) if let Some(template) = party.unmapped() => {
                unmapped = Some(String::from(template));
            }
            Given::Resource(_) | Given::Not(_) => mapped = true,
        }
        entries.push(entry(call.cx.facade, resource_type, version, given)?);
    }
    // A party no version of which is this resource is none, as a read of it answers.
    if let Some(template) = unmapped.filter(|_| !mapped) {
        return Err(party::unmapped(call.loaded, (resource_type, id), &template).into());
    }
    let mut bundle = Object::new();
    bundle.insert(
        String::from("resourceType"),
        Value::String(String::from("Bundle")),
    );
    bundle.insert(String::from("type"), Value::String(String::from("history")));
    bundle.insert(
        String::from("total"),
        Value::Number(fhir_types::codec::Number::from(
            u32::try_from(entries.len()).unwrap_or(u32::MAX),
        )),
    );
    bundle.insert(String::from("entry"), Value::Array(entries));
    Ok(reply::resource(StatusCode::OK, &bundle, &[]))
}

/// Returns one `history` Bundle entry: the version, its request and its
/// response (<https://hl7.org/fhir/R4/bundle.html#history>).
///
/// A version that deletes the resource is a `DELETE` with none
/// (<https://hl7.org/fhir/R4/http.html#history>). One that is not given has the
/// `OperationOutcome` that says why in its response. That deviates from the same
/// section: "If the entry.request.method is a PUT or a POST, the entry SHALL contain a
/// resource." No specification says what a server does with a version it cannot give:
/// our own design, since leaving it out would hide that it exists.
fn entry(
    facade: &Facade,
    resource_type: &str,
    version: &ObjectVersionId,
    given: Given,
) -> Result<Value, Refusal> {
    let location = party::location(facade, resource_type, version);
    let id = version.versioned_object_id();
    let (method, status) = match given {
        Given::Deleted => ("DELETE", "204"),
        _ if version.version_tree_id().is_first() => ("POST", "201"),
        _ => ("PUT", "200"),
    };
    let url = if method == "POST" {
        String::from(resource_type)
    } else {
        format!("{resource_type}/{}", id.value())
    };
    let mut request = Object::new();
    request.insert(String::from("method"), Value::String(String::from(method)));
    request.insert(String::from("url"), Value::String(url));
    let mut response = Object::new();
    response.insert(String::from("status"), Value::String(String::from(status)));
    response.insert(String::from("location"), Value::String(location.clone()));
    response.insert(
        String::from("etag"),
        Value::String(format!("W/\"{}\"", version.version_tree_id().value())),
    );
    let mut entry = Object::new();
    entry.insert(String::from("fullUrl"), Value::String(location));
    match given {
        Given::Resource(resource) => {
            entry.insert(String::from("resource"), Value::Object(resource));
        }
        Given::Deleted => {}
        Given::Not(party) => {
            let outcome = encoded(&[party.listed()]).map_err(|error| reply::exception(&error))?;
            response.insert(String::from("outcome"), Value::Object(outcome));
        }
    }
    entry.insert(String::from("request"), Value::Object(request));
    entry.insert(String::from("response"), Value::Object(response));
    Ok(Value::Object(entry))
}

/// Answers one party version as its resource.
async fn answer(
    facade: &Facade,
    loaded: &Loaded,
    (resource_type, id): (&str, &str),
    held: &party::Held,
) -> Result<axum::response::Response, Refusal> {
    let programs = facade.programs();
    let accepted = party::accept(&programs, loaded, (resource_type, id), held)?;
    let resource = party::render(facade.renders(), &accepted).await?;
    Ok(answered(&resource, held))
}

/// Returns the `200` of `resource`, rendered from the version `held` holds.
fn answered(resource: &Object, held: &party::Held) -> axum::response::Response {
    reply::resource(
        StatusCode::OK,
        resource,
        &[Header::entity_tag(held.version.version_tree_id().value())],
    )
}

/// Returns the party class `loaded` serves.
pub(crate) fn class_of(
    loaded: &Loaded,
) -> Result<openehr_mapping_core::party::PartyClass, Refusal> {
    loaded.program().party().ok_or_else(|| {
        reply::refusal(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception).diagnosing(format!(
                "the context {} is served as a party and compiled no party context",
                loaded.program().context()
            )),
        )
    })
}
