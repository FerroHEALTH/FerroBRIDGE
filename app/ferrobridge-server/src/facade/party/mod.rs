// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The resources a party context serves, over the ITS-REST 1.1.0 Demographic
//! API, DEVELOPMENT.
//!
//! A party program (`Program::party`) maps one FHIR resource type to a
//! demographic `PARTY`: `Patient` and `Practitioner` to a `PERSON`,
//! `PractitionerRole` to a `ROLE`, `Organization` to an `ORGANISATION`, as the
//! loaded mapping files say. The facade reads, vreads, lists the history of,
//! creates, updates and deletes it through the generated Demographic client
//! behind `[cdr] demographic`, and writes no identity-map entry: the FHIR id
//! is the party's `versioned_object_uid`, the object id of its
//! `OBJECT_VERSION_ID`, which only stays stable across versions (RM Common IM
//! §`OBJECT_VERSION_ID`), and `meta.versionId` is the version tree id. An R4
//! `Resource.id` "never changes" (<https://hl7.org/fhir/R4/resource.html>).
//! A `Patient` create also gives the new party its EHR when the facade
//! creates EHRs (`provision`), which records only the subject's `ehr_id`.
//! Every CDR refusal reaches the wire through
//! [`crate::facade::status::demographic`]. No specification governs a party
//! context or the correspondences: our own design.
//!
//! The Demographic API has no search or list operation, so a party type
//! offers no search unless `[facade.party_search]` configures one through
//! Cadasto's experimental AQL demographic extension
//! (`crate::facade::search::party`), and the `CapabilityStatement` says so.
//!
//! This module owns what every party interaction shares: the `Call` it
//! serves, its admission, the party it opens and the read of one version.

#![expect(
    clippy::disallowed_types,
    reason = "the FHIR facade reads and writes FHIR resources as JSON at its wire"
)]

mod death;
pub(crate) mod ehds;
pub(crate) mod ended;
pub(crate) mod names;
pub(crate) mod not_given;
mod on_record;
pub(crate) mod provision;
pub(crate) mod read;
mod registration;
mod replaced;
pub(crate) mod unkept;
pub(crate) mod write;

use ferrohealth_smart::resource::Access;
use ferrohealth_smart::resource::Compartment;
use ferrohealth_smart::scope::Permission;
use fhir_types::codec::Object;
use fhir_types::codec::Value;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_mapping_core::party::CanonicalParty;
use openehr_mapping_core::party::PartyClass;

use crate::cdr::Answered;
use crate::cdr::CdrClient;
use crate::cdr::demographic::Demographic;
use crate::cdr::error::CdrError;
use crate::cdr::error::Upstream;
use crate::facade::Facade;
use crate::facade::context::Context;
use crate::facade::handlers::Body;
use crate::facade::ingest::Cause;
use crate::facade::ingest::Refused;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;
use crate::facade::programs::Programs;
use crate::facade::reply;
use crate::facade::reply::Refusal;
use crate::facade::status;
use crate::terminology::Direction;
use crate::terminology::Translator;
use fhirconnect::engine::demographics::Demographics;
use fhirconnect::engine::outcome::Outcome;
use fhirconnect::engine::traverse::error::EngineError;
use openehr_its::rest::client::ClientError;

/// The label every surface the Demographic API backs carries.
pub const LABEL: &str = "ITS-REST 1.1.0 Demographic API, DEVELOPMENT";

/// The `RESOURCE` of the `CapabilityStatement` documentation of a party type.
pub const DOCUMENTATION: &str = "Served from a demographic PARTY over the ITS-REST 1.1.0 Demographic API, DEVELOPMENT. The id is the party's versioned_object_uid and meta.versionId its version tree id. The Demographic API has no search or list operation, so this type offers no search, and a create with If-None-Exist is refused.";

/// The `RESOURCE` of the `CapabilityStatement` documentation of a party type
/// `[facade.party_search]` searches.
pub const SEARCHED_DOCUMENTATION: &str = "Served from a demographic PARTY over the ITS-REST 1.1.0 Demographic API, DEVELOPMENT. The id is the party's versioned_object_uid and meta.versionId its version tree id. The Demographic API has no search or list operation, so this type is searched by identifier only, through the Cadasto experimental AQL demographic extension.";

/// One party as the CDR holds it: its canonical JSON and its version.
#[derive(Debug)]
pub(crate) struct Held {
    /// The canonical JSON of the party.
    pub(crate) value: serde_json::Value,
    /// The version the CDR answered.
    pub(crate) version: ObjectVersionId,
}

/// Returns the Demographic API of `client`.
///
/// A party program loads only with `[cdr] demographic` set
/// ([`crate::facade::programs::check_parties`]), so an absent API is a
/// deployment fault.
pub(crate) fn demographic(client: &CdrClient) -> Result<Demographic<'_>, Refused> {
    client.demographic().ok_or_else(|| {
        Refused::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception).diagnosing(format!(
                "a party program is loaded and the {LABEL} is off: set [cdr] demographic"
            )),
        )
    })
}

/// Checks that `access` lets `permission` on `resource_type` reach the party
/// `id` names.
///
/// A party is the resource, so a `patient/` token reaches the one `Patient`
/// whose id its launch context names and no other party ("the `patient`
/// launch context" names that `Patient`,
/// <https://hl7.org/fhir/smart-app-launch/scopes-and-launch-context.html>).
/// No specification governs the mapping onto a party: our own design.
pub(crate) fn admit(
    access: &Access,
    permission: Permission,
    resource_type: &str,
    id: Option<&str>,
) -> Result<(), Refusal> {
    match access.reach(permission, resource_type) {
        Some(Compartment::Any) => Ok(()),
        Some(Compartment::Patient(patient))
            if resource_type == "Patient" && id == Some(patient.as_str()) =>
        {
            Ok(())
        }
        Some(Compartment::Patient(_)) | None => Err(crate::facade::guard::forbidden()),
    }
}

/// The request one party interaction serves: its [`Context`] and the party
/// program of the type.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Call<'a> {
    /// The request.
    pub(crate) cx: Context<'a>,
    /// The party program of the type.
    pub(crate) loaded: &'a Loaded,
}

impl<'a> Call<'a> {
    /// Returns the call of the request `cx` on the party program `loaded`.
    #[must_use]
    pub(crate) const fn new(cx: Context<'a>, loaded: &'a Loaded) -> Self {
        Self { cx, loaded }
    }

    /// Admits the call on the party `id` names and opens the party, the
    /// first steps of a read, a history and a delete.
    ///
    /// # Errors
    ///
    /// Returns the [`Refusal`] of [`Self::admit`] or [`Self::connect`].
    pub(crate) async fn open(
        &self,
        permission: Permission,
        party: (&str, &str),
        body: Body,
    ) -> Result<Opened, Refusal> {
        let uid = self.admit(permission, party, body)?;
        self.connect(uid).await
    }

    /// Opens the party `uid` names: the CDR client the call runs through and
    /// the class of the party the program maps.
    ///
    /// # Errors
    ///
    /// Returns the [`Refusal`] of the client, of a CDR with no Demographic
    /// API or of a program of no party class.
    pub(crate) async fn connect(&self, uid: HierObjectId) -> Result<Opened, Refusal> {
        let client = self
            .cx
            .facade
            .client_for(self.cx.headers, self.cx.access)
            .await?;
        let (_, class) = reach(&client, self.loaded)?;
        Ok(Opened { uid, client, class })
    }

    /// Admits the call on the party `id` names and returns its id: the
    /// request shape the route takes, then the caller's `permission` on the
    /// type.
    ///
    /// # Errors
    ///
    /// Returns the [`Refusal`] of the first check that fails.
    pub(crate) fn admit(
        &self,
        permission: Permission,
        (resource_type, id): (&str, &str),
        body: Body,
    ) -> Result<HierObjectId, Refusal> {
        crate::facade::handlers::guard(self.cx.headers, self.cx.uri, body)?;
        admit(self.cx.access, permission, resource_type, Some(id))?;
        party_id(resource_type, id)
    }
}

/// One party a call has opened: its id, the CDR client and its class.
#[derive(Debug)]
pub(crate) struct Opened {
    /// The `versioned_object_uid` of the party.
    pub(crate) uid: HierObjectId,
    /// The client the call reaches the CDR through.
    client: CdrClient,
    /// The class of the party the program maps.
    class: PartyClass,
}

impl Opened {
    /// Returns the Demographic API the party is reached through, and its
    /// class.
    ///
    /// # Errors
    ///
    /// Returns the `500` of a CDR with no Demographic API.
    pub(crate) fn party(&self) -> Result<(Demographic<'_>, PartyClass), Refusal> {
        Ok((demographic(&self.client)?, self.class))
    }

    /// Reads the latest version of the party.
    ///
    /// # Errors
    ///
    /// Returns the [`Refusal`] of [`get`].
    pub(crate) async fn latest(&self, resource_type: &str) -> Result<Held, Refusal> {
        let (demographic, class) = self.party()?;
        Ok(get(demographic, class, resource_type, self.uid.value()).await?)
    }

    /// Returns the client the call reaches the CDR through.
    pub(crate) const fn client(&self) -> &CdrClient {
        &self.client
    }
}

/// Returns the Demographic API of `client` and the class of the party
/// `loaded` maps, the pair every party read and write goes through.
///
/// # Errors
///
/// Returns the `500` of a CDR with no Demographic API or a program of no
/// party class.
pub(crate) fn reach<'client>(
    client: &'client CdrClient,
    loaded: &Loaded,
) -> Result<(Demographic<'client>, PartyClass), Refusal> {
    Ok((demographic(client)?, read::class_of(loaded)?))
}

/// Reads `id` as the `versioned_object_uid` of a party.
///
/// An id that is no `uid` names no party, so it is `404`.
pub(crate) fn party_id(resource_type: &str, id: &str) -> Result<HierObjectId, Refusal> {
    HierObjectId::new(id).map_err(|error| {
        reply::refusal(
            StatusCode::NOT_FOUND,
            Issue::error(IssueType::NotFound).diagnosing(format!(
                "{resource_type}/{id} names no party: {}",
                ferrohealth_server::run::chain(&error)
            )),
        )
    })
}

/// Returns the refusal a CDR answer outside the documented successes renders
/// as: its row in the Demographic table, or the undocumented row.
pub(crate) fn refused(upstream: &Upstream) -> Refused {
    let answer = status::demographic::of_demographic_refusal(upstream).unwrap_or_else(|| {
        status::Answer::new(
            status::UNDOCUMENTED,
            format!(
                "the {LABEL} answered {} outside the operation's documented answers",
                upstream.status()
            ),
        )
    });
    Refused::of_answer(&answer)
}

/// Returns the refusal a call that reached no documented answer renders as.
pub(crate) fn client_refusal(error: &CdrError) -> Refused {
    Refused::of_answer(&status::of_client_error(error))
}

/// Returns the version the `ETag` of a successful answer names.
pub(crate) fn version_of(
    operation: &'static str,
    upstream: &Upstream,
    etag: Option<&str>,
) -> Result<ObjectVersionId, Refused> {
    crate::cdr::version_from_etag(operation, upstream.status(), etag)
        .map_err(|error| client_refusal(&error))
}

/// Reads the party `uid` names, a `versioned_object_uid` for the latest
/// version or an `OBJECT_VERSION_ID` for one version.
///
/// A party the CDR reports deleted (`204`) is `410`.
pub(crate) async fn get(
    demographic: Demographic<'_>,
    class: PartyClass,
    resource_type: &str,
    uid: &str,
) -> Result<Held, Refused> {
    match fetch(demographic, class, uid).await? {
        Fetched::Held(held) => Ok(held),
        Fetched::Deleted => Err(gone(resource_type, uid)),
        Fetched::Absent(upstream) => Err(refused(&upstream)),
    }
}

/// Reads the latest version of the party `uid` names, `None` when the CDR
/// holds none (`404`) or reports it deleted (`204`).
///
/// A search by `_id` matches the party or nothing, so neither answer is a
/// refusal there (no specification governs this: our own design).
pub(crate) async fn find(
    demographic: Demographic<'_>,
    class: PartyClass,
    uid: &str,
) -> Result<Option<Held>, Refused> {
    Ok(match fetch(demographic, class, uid).await? {
        Fetched::Held(held) => Some(held),
        Fetched::Deleted | Fetched::Absent(_) => None,
    })
}

/// What the CDR answered for a party `uid`.
enum Fetched {
    /// The version it holds.
    Held(Held),
    /// It reports the party deleted (`204`).
    Deleted,
    /// It holds none (`404`), with the answer it gave.
    Absent(Upstream),
}

/// Reads the party `uid` names, the latest version for a `HIER_OBJECT_ID`
/// or one version for an `OBJECT_VERSION_ID`.
async fn fetch(
    demographic: Demographic<'_>,
    class: PartyClass,
    uid: &str,
) -> Result<Fetched, Refused> {
    macro_rules! fetch_as {
        ($call:ident, $outcome:ident) => {{
            use openehr_its::rest::generated::demographic::client::$outcome;
            let Answered { outcome, upstream } = demographic
                .$call(uid, None)
                .await
                .map_err(|error| unread(&error))?
                .answered;
            match outcome {
                $outcome::Ok { body, headers } => Fetched::Held(Held {
                    value: openehr_its::json::to_canonical_value(&body),
                    version: version_of(stringify!($call), &upstream, headers.etag.as_deref())?,
                }),
                $outcome::NoContent => Fetched::Deleted,
                $outcome::NotFound { .. } => Fetched::Absent(upstream),
            }
        }};
    }
    Ok(match class {
        PartyClass::Person => fetch_as!(person_get, PersonGetOutcome),
        PartyClass::Organisation => fetch_as!(organisation_get, OrganisationGetOutcome),
        PartyClass::Role => fetch_as!(role_get, RoleGetOutcome),
    })
}

/// Returns the refusal of a read of one party that `error` ended, marked as one that
/// says something of the party when its body does not decode or the CDR answers `403`.
fn unread(error: &CdrError) -> Refused {
    let refused = client_refusal(error);
    match *error {
        CdrError::Client { ref source, .. } if matches!(**source, ClientError::Body { .. }) => {
            refused.with_cause(Cause::PartyUnreadable)
        }
        CdrError::Client { ref source, .. }
            if matches!(**source, ClientError::Forbidden { .. }) =>
        {
            refused.with_cause(Cause::PartyWithheld)
        }
        _ => refused,
    }
}

/// Whether a program of `programs` reads the definition `held` stands under as the
/// resource `serving` serves.
pub(crate) fn served(programs: &Programs, serving: &Loaded, held: &Held) -> bool {
    template_of(held)
        .and_then(|stored| programs.reader(serving, stored))
        .is_some()
}

/// Returns the template `held` stands under, when it names one.
pub(crate) fn template_of(held: &Held) -> Option<&str> {
    held.value
        .pointer("/archetype_details/template_id/value")
        .and_then(serde_json::Value::as_str)
}

/// Returns the `410` of a party the CDR reports deleted.
fn gone(resource_type: &str, uid: &str) -> Refused {
    Refused::new(
        StatusCode::GONE,
        Issue::error(IssueType::Deleted)
            .diagnosing(format!("{resource_type}/{uid} is deleted in the {LABEL}")),
    )
}

/// One party of the CDR with the program that reads it.
pub(crate) struct Accepted<'a> {
    /// The program over the definition the party stands under.
    pub(crate) reader: &'a Loaded,
    /// The party.
    pub(crate) party: CanonicalParty,
    /// Its version.
    pub(crate) version: ObjectVersionId,
}

/// Returns the `404` of the party `id` names, which stands under `template`, a
/// definition no mapping reads as the resource `serving` serves.
fn unmapped(serving: &Loaded, (resource_type, id): (&str, &str), template: &str) -> Refused {
    Refused::new(
        StatusCode::NOT_FOUND,
        Issue::error(IssueType::NotFound).diagnosing(format!(
            "{resource_type}/{id} is a party of the template {template}, and this server serves \
             {resource_type} from {}",
            serving.program().template().id().as_str()
        )),
    )
}

/// Returns the party `held` carries with the program of `programs` that reads it
/// as the resource `serving` serves.
///
/// A party of a definition neither `serving` nor an earlier one maps is no
/// resource this server serves, so it is `404` (no specification governs this:
/// our own design).
pub(crate) fn accept<'a>(
    programs: &'a Programs,
    serving: &'a Loaded,
    (resource_type, id): (&str, &str),
    held: &Held,
) -> Result<Accepted<'a>, Refused> {
    crate::cdr::reach::touched(
        crate::cdr::reach::Touch::Read,
        None,
        crate::cdr::reach::canonical(&held.value),
    );
    let template = template_of(held);
    let Some(reader) = template.and_then(|stored| programs.reader(serving, stored)) else {
        return Err(unmapped(
            serving,
            (resource_type, id),
            template.unwrap_or("(none)"),
        ));
    };
    programs.ready(reader)?;
    let party = reader.index().accept_party(&held.value).map_err(|error| {
        Refused::new(
            StatusCode::BAD_GATEWAY,
            Issue::error(IssueType::Exception).diagnosing(format!(
                "the {LABEL} answered {resource_type}/{id} with a party the template does not \
                 admit: {}",
                ferrohealth_server::run::chain(&error)
            )),
        )
        .with_cause(Cause::PartyUnreadable)
    })?;
    Ok(Accepted {
        reader,
        party,
        version: held.version.clone(),
    })
}

/// Maps `accepted` back to a resource carrying its id and version, translating
/// through `translator` and resolving party references through
/// `demographics`.
pub(crate) async fn render(
    (translator, demographics): (&Translator, &dyn Demographics),
    accepted: &Accepted<'_>,
) -> Result<Object, Refused> {
    let loaded = accepted.reader;
    let session = translator.session();
    let outcome = session
        .run(Direction::ToFhir, |terminology| {
            crate::facade::engine::party_outbound(
                loaded.program(),
                loaded.index(),
                &accepted.party,
                terminology,
                demographics,
            )
        })
        .await
        .map_err(|error| unrendered(&error, accepted))?;
    let Value::Object(mut resource) = outcome.into_value() else {
        return Err(Refused::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception)
                .diagnosing("the party program produced no resource object"),
        ));
    };
    crate::facade::handlers::complete::address(
        &session,
        &mut resource,
        loaded.program().resource().as_str(),
    )
    .await?;
    stamp(&mut resource, &accepted.version);
    claim(&mut resource, loaded.program().profile().url().as_str());
    Ok(resource)
}

/// Returns the refusal of `accepted`, which `error` kept from being rendered.
pub(crate) fn unrendered(error: &EngineError, accepted: &Accepted<'_>) -> Refused {
    if not_given::is_death_unclear(error) {
        return not_given::death_unclear(&format!(
            "{}/{}",
            accepted.reader.program().resource().as_str(),
            accepted.version.versioned_object_id().value()
        ));
    }
    let refused = Refused::of_answer(&status::of_outbound_refusal(error));
    if crate::terminology::failed_upstream(error) {
        return refused;
    }
    refused.with_cause(Cause::PartyUnreadable)
}

/// Returns the resource of `accepted` with its `identifier` alone, which is all
/// the identity source is asked by.
///
/// What else the record says of the person, such as a death that contradicts
/// itself, must not keep their results and their allergies from a reader.
pub(crate) async fn identifiers(
    (translator, demographics): (&Translator, &dyn Demographics),
    accepted: &Accepted<'_>,
) -> Result<Value, Refused> {
    let loaded = accepted.reader;
    let program = loaded.program().of_element("identifier");
    translator
        .run(Direction::ToFhir, |terminology| {
            crate::facade::engine::party_outbound(
                &program,
                loaded.index(),
                &accepted.party,
                terminology,
                demographics,
            )
        })
        .await
        .map(Outcome::into_value)
        .map_err(|error| unrendered(&error, accepted))
}

/// Writes the profile the party context names into `meta.profile`, as a
/// rendered entry claims its context's profile.
fn claim(resource: &mut Object, profile: &str) {
    if let Some(Value::Object(meta)) = resource.get_mut("meta") {
        meta.insert(
            String::from("profile"),
            Value::Array(vec![Value::String(profile.to_owned())]),
        );
    }
}

/// Writes the id and `meta.versionId` a party version gives its resource.
pub(crate) fn stamp(resource: &mut Object, version: &ObjectVersionId) {
    crate::identity::stamp(
        resource,
        version.versioned_object_id().value(),
        version.version_tree_id().value(),
        None,
    );
}

/// Returns the `[base]/[type]/[id]/_history/[vid]` of a party version.
pub(crate) fn location(facade: &Facade, resource_type: &str, version: &ObjectVersionId) -> String {
    format!(
        "{}/{resource_type}/{}/_history/{}",
        facade.settings().base_url.trim_end_matches('/'),
        version.versioned_object_id().value(),
        version.version_tree_id().value()
    )
}

/// Refuses a write of `party`, the canonical JSON of a party the request
/// would commit or replace, when it carries a binding key: a `DV_IDENTIFIER`
/// whose `issuer` is one the facade is configured with.
///
/// A party bound to a login is provisioned through the CDR's SCIM service and
/// written only by an administrator or that SCIM client, so the facade
/// answers `403` before it commits anything (no specification governs the
/// binding: our own design).
pub(crate) fn unbound(
    facade: &Facade,
    resource_type: &str,
    party: &serde_json::Value,
) -> Result<(), Refusal> {
    let issuers = facade.binding_issuers();
    if issuers.is_empty() {
        return Ok(());
    }
    match binding_issuer(party, issuers) {
        None => Ok(()),
        Some(issuer) => Err(reply::refusal(
            StatusCode::FORBIDDEN,
            Issue::error(IssueType::Forbidden).diagnosing(format!(
                "this {resource_type} carries a binding identifier of {issuer}: a party bound \
                 to a login is provisioned through SCIM and never written through the facade"
            )),
        )),
    }
}

/// Whether `party` names the health record it is the person of: an element
/// named by the code `record_subject` of the draft openEHR access terminology
/// `openehr_access`, in any definition.
pub(crate) fn names_a_record(party: &serde_json::Value) -> bool {
    match party {
        serde_json::Value::Object(members) => {
            let code = |path: &str| party.pointer(path).and_then(serde_json::Value::as_str);
            (code("/name/defining_code/code_string") == Some("record_subject")
                && code("/name/defining_code/terminology_id/value") == Some("openehr_access"))
                || members.values().any(names_a_record)
        }
        serde_json::Value::Array(items) => items.iter().any(names_a_record),
        _ => false,
    }
}

/// Returns the first of `issuers` a `DV_IDENTIFIER` anywhere in `value`
/// names as its `issuer`.
fn binding_issuer<'a>(value: &serde_json::Value, issuers: &'a [String]) -> Option<&'a str> {
    match value {
        serde_json::Value::Object(members) => {
            let named = (members.get("_type").and_then(serde_json::Value::as_str)
                == Some("DV_IDENTIFIER"))
            .then(|| members.get("issuer").and_then(serde_json::Value::as_str))
            .flatten()
            .and_then(|issuer| issuers.iter().find(|listed| *listed == issuer));
            named.map(String::as_str).or_else(|| {
                members
                    .values()
                    .find_map(|item| binding_issuer(item, issuers))
            })
        }
        serde_json::Value::Array(items) => {
            items.iter().find_map(|item| binding_issuer(item, issuers))
        }
        _ => None,
    }
}
