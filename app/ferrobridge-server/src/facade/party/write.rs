// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Create, update and delete of a party resource.
//!
//! A create with `If-None-Exist` first looks for the party ([`if_none_exist`]), and one
//! of a `Patient` holds the patient, so nobody is stored twice ([`registration`]).
//! A create maps the resource to a party and commits its first version, and
//! for a party holding relationships a second version that sources them at
//! the uid the CDR assigned, deleting the party again when that second write
//! fails; an update merges what the client changed into the
//! latest version ([`kept`]) and commits it over the one `If-Match` names, or
//! over the latest when the request names none, so a concurrent writer still
//! meets the `412` the CDR answers; a delete removes
//! the latest version
//! (<https://hl7.org/fhir/R4/http.html>). Each answers from the party it sent,
//! under the version the CDR's `ETag` names, and writes no identity-map entry.
//! ITS-REST 1.1.0 Demographic API, DEVELOPMENT. No specification governs the
//! missing-`If-Match` rule: our own design.

use ferrohealth_smart::scope::Permission;
use fhirconnect::engine::kept::Missing;
use fhirconnect::engine::lens::party_ref::NAMESPACE;
use fhirconnect::engine::outcome::Outcome;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::seam::NoReferenceSource;
use fhirconnect::engine::traverse::error::EngineError;
use http::HeaderMap;
use http::StatusCode;
use http::header;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_base::v1_3::base_types::identification::version_tree_id::VersionTreeId;
use openehr_mapping_core::merge::merged;
use openehr_mapping_core::party::CanonicalParty;
use openehr_mapping_core::party::PartyClass;
use openehr_rm::v1_2::demographic::organisation::Organisation;
use openehr_rm::v1_2::demographic::person::Person;
use openehr_rm::v1_2::demographic::role::Role;

use crate::cdr::Answered;
use crate::cdr::Prefer;
use crate::cdr::commit::CommitContext;
use crate::cdr::demographic::Demographic;
use crate::facade::Facade;
use crate::facade::commit::Change;
use crate::facade::handlers::Body;
use crate::facade::handlers::read::parse;
use crate::facade::handlers::search::party::conditional::if_none_exist;
use crate::facade::handlers::write::committed;
use crate::facade::handlers::write::same_id;
use crate::facade::ingest::Cause;
use crate::facade::ingest::Refused;
use crate::facade::ingest::meaning;
use crate::facade::media;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::party;
use crate::facade::party::Accepted;
use crate::facade::party::Call;
use crate::facade::party::on_record;
use crate::facade::party::registration;
use crate::facade::party::registration::Creation;
use crate::facade::party::registration::Registered;
use crate::facade::programs::Loaded;
use crate::facade::reply;
use crate::facade::reply::Header;
use crate::facade::reply::Refusal;
use crate::identity;
use crate::identity::ehr;
use crate::identity::ehr::EhrError;
use crate::identity::ehr::Policy;
use crate::identity::subject::Subject;
use crate::terminology::Direction;

/// `POST [base]/{type}` of a party type.
///
/// The create of a patient who is stored already stores nothing: one with
/// `If-None-Exist` that finds the patient is answered with them, and another is a `409`.
/// One of whom the CDR holds a person with nothing but numbers is stored over that person.
pub(crate) async fn create(
    call: Call<'_>,
    resource_type: &str,
    body: &[u8],
) -> Result<axum::response::Response, Refusal> {
    crate::facade::handlers::guard(call.cx.headers, call.cx.uri, Body::Present)?;
    party::admit(call.cx.access, Permission::Create, resource_type, None)?;
    let client = call
        .cx
        .facade
        .client_for(call.cx.headers, call.cx.access)
        .await?;
    if let Some(answer) = if_none_exist(call, &client, resource_type).await? {
        return Ok(answer);
    }
    let Prepared {
        party: built,
        document,
        losses,
        person,
        ..
    } = prepared(
        call,
        &client,
        (resource_type, None),
        (body, &jiff::Timestamp::now()),
    )
    .await?;
    let initial = commit(call.cx.facade, call.loaded, Change::Creation)?;
    let modification = commit(call.cx.facade, call.loaded, Change::Modification)?;
    let deletion = commit(call.cx.facade, call.loaded, Change::Deleted)?;
    let (registration, built, over) = match &person {
        Some(person) => match registration::hold(call, &client, (person, &document)).await? {
            Registered::Not(registration) => (Some(registration), built, None),
            Registered::Numbered(registration, held) => {
                match on_record::joined(call.loaded, &held, &built) {
                    Ok(joined) => (Some(registration), joined, Some(held.version)),
                    Err(refused) => {
                        registration.end().await;
                        return Err(refused);
                    }
                }
            }
            Registered::As(party) => {
                return if_none_exist(call, &client, resource_type)
                    .await?
                    .ok_or_else(|| registration::standing(&party));
            }
        },
        None => (None, built, None),
    };
    let (party, version) = Creation {
        client: client.clone(),
        loaded: call.loaded.clone(),
        resource_type: resource_type.to_owned(),
        built,
        initial,
        modification,
        deletion,
        registration,
        over,
    }
    .run()
    .await?;
    let written = Accepted {
        reader: call.loaded,
        party,
        version,
    };
    respond(
        call,
        resource_type,
        (&written, &losses),
        (&client, person),
        StatusCode::CREATED,
    )
    .await
}

/// `PUT [base]/{type}/{id}` of a party type.
///
/// R4 update requires the body's id to be the URL's
/// (<https://hl7.org/fhir/R4/http.html#update>).
pub(crate) async fn update(
    call: Call<'_>,
    (resource_type, id): (&str, &str),
    body: &[u8],
) -> Result<axum::response::Response, Refusal> {
    let uid = call.admit(Permission::Update, (resource_type, id), Body::Present)?;
    let opened = call.connect(uid).await?;
    let now = jiff::Timestamp::now();
    let Prepared {
        party: built,
        document,
        missing,
        mut losses,
        person,
    } = prepared(
        call,
        opened.client(),
        (resource_type, Some(id)),
        (body, &now),
    )
    .await?;
    let latest = accepted(call, (resource_type, id), &opened).await?;
    let (demographic, class) = opened.party()?;
    let uid = &opened.uid;
    let party = sourced(call.loaded, &built, uid.value())?;
    let (party, stays) = kept(
        call,
        (resource_type, uid.value()),
        &latest,
        (&party, &document, &missing, &now),
    )
    .await?;
    losses.extend(stays);
    let preceding = preceding(call.cx.headers, &latest.version)?;
    let commit = commit(call.cx.facade, call.loaded, Change::Modification)?;
    let version = commit_party(
        demographic,
        class,
        &party,
        &commit,
        Some((uid.value(), &preceding)),
    )
    .await?;
    if let Some(person) = &person {
        party::provision::record(call.cx.facade.store(), &version, person).await?;
    }
    let written = Accepted {
        reader: call.loaded,
        party,
        version,
    };
    respond(
        call,
        resource_type,
        (&written, &losses),
        (opened.client(), person),
        StatusCode::OK,
    )
    .await
}

/// Returns the version `standing` with what the client changed of it, `built` being
/// the party of the resource it sent and `missing` what that party does not hold of it,
/// with each `period` the client took out and the record keeps.
///
/// A read shows a part of a party, so a client cannot know what else it holds,
/// such as the reference to a health record. What the client was shown is the
/// standing version mapped out and back in ([`openehr_mapping_core::merge`]).
/// An address or a number that `document`, the resource, ends or gives another end than
/// the record is refused ([`party::ended`]), and so is a new identifier without a type
/// ([`party::ehds`]).
/// R4 replaces the resource (<https://hl7.org/fhir/R4/http.html#update>), and says
/// nothing of what it does not show: our own design.
///
/// # Errors
///
/// Returns a `422` when an address or a number has ended, when a new identifier of a
/// `Patient` has no type, when the standing version
/// does not map back in, or when a change cannot be told to belong to one of its nodes.
async fn kept(
    call: Call<'_>,
    (resource_type, uid): (&str, &str),
    standing: &party::Held,
    (built, document, missing, now): (
        &CanonicalParty,
        &fhir_types::codec::Value,
        &[Missing],
        &jiff::Timestamp,
    ),
) -> Result<(CanonicalParty, Vec<Warning>), Refusal> {
    let (facade, loaded) = (call.cx.facade, call.loaded);
    let refused = |why: String| {
        reply::refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            Issue::error(IssueType::NotSupported).diagnosing(format!(
                "{resource_type}/{uid} is not updated, since the record holds more than this server shows of it and the change would lose some of that: {why}"
            )),
        )
    };
    let programs = facade.programs();
    let accepted = party::accept(&programs, loaded, (resource_type, uid), standing)?;
    let shown = facade
        .translator()
        .run(Direction::ToFhir, |terminology| {
            crate::facade::engine::party_outbound(
                accepted.reader.program(),
                accepted.reader.index(),
                &accepted.party,
                terminology,
                facade.demographics(),
            )
        })
        .await
        .map_err(|error| Refusal::from(party::unrendered(&error, &accepted)))?;
    party::ehds::typed_identifiers(loaded, document, Some(shown.value()))?;
    let base = facade
        .translator()
        .run(Direction::ToOpenehr, |terminology| {
            crate::facade::engine::party_inbound(
                loaded.program(),
                loaded.index(),
                shown.value(),
                now,
                terminology,
                facade.demographics(),
            )
        })
        .await
        .map_err(|error| {
            if crate::terminology::failed_upstream(&error) {
                return Refusal::from(crate::facade::ingest::refusal::engine_refusal(&error));
            }
            refused(ferrohealth_server::run::chain(&error))
        })?;
    let unkept = self::missing(facade, loaded, shown.value(), &base).await?;
    let sent = party::ended::Party { document, missing };
    let given = party::ended::Party {
        document: shown.value(),
        missing: &unkept,
    };
    let mut ended = party::ended::issues(sent, Some(given), now);
    let party::ended::TakenOut {
        refused: held,
        mut stays,
    } = party::ended::taken_out(sent, given, now);
    ended.extend(held);
    if !ended.is_empty() {
        return Err(Refused::of(StatusCode::UNPROCESSABLE_ENTITY, ended).into());
    }
    let base = sourced(loaded, base.value(), uid)?;
    let versions = (&standing.value, base.value(), built.value());
    let death = party::death::settled(loaded, versions, (shown.value(), document));
    let versions = match &death {
        Some(death) => {
            stays.extend(death.told.iter().cloned());
            (&death.standing, &death.base, built.value())
        }
        None => versions,
    };
    let merged =
        merged(loaded.index(), versions).map_err(|unclear| refused(unclear.to_string()))?;
    let merged = of_this_write(merged, built.value());
    loaded
        .index()
        .accept_party(&merged)
        .map(|party| (party, stays))
        .map_err(|error| Refusal::from(unbuilt(error)))
}

/// Returns `party` with the uid and the archetype of `built`, which say what this
/// write is and not what the record held.
///
/// A party under an earlier definition is written under the present one: RM
/// Demographic IM gives `VERSIONED_PARTY` no invariant on the archetype of its
/// versions, as `VERSIONED_COMPOSITION` has. A node the present one has no place
/// for refuses the write by its path.
#[expect(
    clippy::disallowed_types,
    reason = "the party is openEHR canonical JSON, the value seam of openehr-mapping-core"
)]
fn of_this_write(mut party: serde_json::Value, built: &serde_json::Value) -> serde_json::Value {
    if let Some(members) = party.as_object_mut() {
        for key in ["uid", "archetype_node_id", "archetype_details"] {
            match built.get(key) {
                Some(value) => members.insert(String::from(key), value.clone()),
                None => members.remove(key),
            };
        }
    }
    party
}

/// `DELETE [base]/{type}/{id}` of a party type: the latest version is
/// deleted, and the answer is `204`. A person a health record is about is not
/// deleted ([`unrecorded`]), and with an `If-Match` that names another version nobody is,
/// so a correction made since is not lost (`412`).
pub(crate) async fn delete(
    call: Call<'_>,
    (resource_type, id): (&str, &str),
) -> Result<axum::response::Response, Refusal> {
    let opened = call
        .open(Permission::Delete, (resource_type, id), Body::Absent)
        .await?;
    let latest = accepted(call, (resource_type, id), &opened).await?;
    let named = preceding(call.cx.headers, &latest.version)?;
    if named != latest.version {
        return Err(reply::refusal(
            StatusCode::PRECONDITION_FAILED,
            Issue::error(IssueType::Conflict).diagnosing(format!(
                "If-Match does not name the latest version of {resource_type}/{id}, so it is not deleted: read it again, since somebody changed it"
            )),
        ));
    }
    unrecorded(call, (resource_type, id), &opened, &latest).await?;
    let (demographic, class) = opened.party()?;
    let commit = commit(call.cx.facade, call.loaded, Change::Deleted)?;
    delete_version((demographic, class), &latest.version, &commit).await?;
    Ok(reply::minimal(StatusCode::NO_CONTENT, &[]))
}

/// Refuses the deletion of a person a health record is about: the record would
/// stay and name nobody.
///
/// A record is known by the reference the person holds to it, by the pseudonym
/// the map recorded for the party, and for a `Patient` by the one the identity
/// source answers. R4 lets a server refuse a delete for referential integrity
/// (<https://hl7.org/fhir/R4/http.html#delete>); which ones is our own design.
///
/// # Errors
///
/// Returns a `409` when there is a record, and the refusal of a lookup that did
/// not say who the patient is, since a record is then not ruled out.
async fn unrecorded(
    call: Call<'_>,
    (resource_type, id): (&str, &str),
    opened: &party::Opened,
    latest: &party::Held,
) -> Result<(), Refusal> {
    let recorded = || {
        reply::refusal(
            StatusCode::CONFLICT,
            Issue::error(IssueType::Conflict).diagnosing(format!(
                "{resource_type}/{id} is the person a health record is about, so it is not deleted: the record would stay and name nobody"
            )),
        )
    };
    if party::names_a_record(&latest.value) {
        return Err(recorded());
    }
    let (facade, client) = (call.cx.facade, opened.client());
    let known = facade
        .store()
        .person_of_party(id)
        .await
        .map_err(|error| crate::facade::handlers::write::store_refusal(&error))?;
    let mut persons: Vec<identity::person::Person> = known.into_iter().map(Into::into).collect();
    if resource_type == party::provision::PATIENT {
        let subject = Subject::Patient(id.to_owned());
        match facade
            .patients(client, call.cx.access)
            .look_up(subject)
            .await
        {
            Ok(found) => persons.extend(found),
            // NOTE: no specification governs this: our own design; a patient the identity source
            // cannot be asked about, or does not know, has no pseudonym, so no record of the bridge.
            Err(refused)
                if matches!(
                    refused.cause(),
                    Some(Cause::NoAcceptedIdentifier | Cause::PatientUnknown)
                ) => {}
            Err(refused) => {
                return Err(refused
                    .with_issue(Issue::error(IssueType::Conflict).diagnosing(format!(
                        "{resource_type}/{id} is not deleted, since a health record cannot be ruled out"
                    )))
                    .into());
            }
        }
    }
    for person in &persons {
        match ehr::resolve(client, facade.store(), person, Policy::Existing).await {
            Ok(_) | Err(EhrError::Merged) => return Err(recorded()),
            Err(EhrError::Absent) => {}
            Err(error) => return Err(crate::facade::ingest::refusal::ehr_refusal(&error).into()),
        }
    }
    Ok(())
}

/// Reads the latest version of the opened party and refuses one that is no
/// party of the program or that a patient record binds.
///
/// # Errors
///
/// Returns the [`Refusal`] of the read or of either check.
async fn accepted(
    call: Call<'_>,
    (resource_type, id): (&str, &str),
    opened: &party::Opened,
) -> Result<party::Held, Refusal> {
    let latest = opened.latest(resource_type).await?;
    let programs = call.cx.facade.programs();
    party::accept(&programs, call.loaded, (resource_type, id), &latest)?;
    party::unbound(call.cx.facade, resource_type, &latest.value)?;
    Ok(latest)
}

/// Deletes the party version `version` names, which must be its latest
/// (ITS-REST 1.1.0 Demographic API, `person_delete` and its siblings: "The
/// `uid_based_id` MUST be in a form of an `OBJECT_VERSION_ID` identifier taken
/// from the last (most recent) `VERSION.uid.value`").
async fn delete_version(
    (demographic, class): (Demographic<'_>, PartyClass),
    version: &ObjectVersionId,
    commit: &CommitContext,
) -> Result<(), Refused> {
    macro_rules! delete_as {
        ($call:ident, $outcome:ident) => {{
            use openehr_its::rest::generated::demographic::client::$outcome;
            let Answered { outcome, upstream } = demographic
                .$call(version, commit)
                .await
                .map_err(|error| party::client_refusal(&error))?
                .answered;
            match outcome {
                $outcome::NoContent { .. } => Ok(()),
                _ => Err(party::refused(&upstream)),
            }
        }};
    }
    match class {
        PartyClass::Person => delete_as!(person_delete, PersonDeleteOutcome),
        PartyClass::Organisation => delete_as!(organisation_delete, OrganisationDeleteOutcome),
        PartyClass::Role => delete_as!(role_delete, RoleDeleteOutcome),
    }
}

/// The party a resource builds, before anything of it is committed.
struct Prepared {
    /// The party.
    party: CanonicalParty,
    /// The resource as it was sent.
    document: fhir_types::codec::Value,
    /// Each element of the resource the party does not hold.
    missing: Vec<Missing>,
    /// What the resource holds and the party does not, which a client is told.
    losses: Vec<Warning>,
    /// The person a `Patient` is.
    person: Option<identity::person::Person>,
}

/// Reads `body` as a `resource_type`, the id `id` names for an update, and
/// builds the party it describes, refused while it names a bound party and when
/// an element that changes what it says has no place in it ([`meaning`]) or, for a
/// create, when an address or a number has ended ([`party::ended`]) or an identifier
/// has no type ([`party::ehds`]),
/// with the pseudonym of a `Patient` asked through `client`.
async fn prepared(
    call: Call<'_>,
    client: &crate::cdr::CdrClient,
    (resource_type, id): (&str, Option<&str>),
    (body, now): (&[u8], &jiff::Timestamp),
) -> Result<Prepared, Refusal> {
    let inbound = parse(body, resource_type)?;
    if let Some(id) = id {
        same_id(&inbound, id)?;
    }
    if id.is_none() {
        party::ehds::typed_identifiers(call.loaded, inbound.document(), None)?;
    }
    let built = build(call.cx.facade, call.loaded, inbound.document(), now).await?;
    let missing = missing(call.cx.facade, call.loaded, inbound.document(), &built).await?;
    let mut unkept = party::unkept::issues(inbound.document(), &missing);
    if id.is_none() {
        unkept.extend(party::ended::issues(
            party::ended::Party {
                document: inbound.document(),
                missing: &missing,
            },
            None,
            now,
        ));
    }
    if !unkept.is_empty() {
        return Err(Refused::of(StatusCode::UNPROCESSABLE_ENTITY, unkept).into());
    }
    party::unbound(call.cx.facade, resource_type, built.value().value())?;
    let person = party::provision::pseudonym(
        call.cx.facade,
        (call.cx.access, client),
        resource_type,
        inbound.document(),
    )
    .await?;
    let losses = meaning::losses(
        (inbound.document(), &NoReferenceSource),
        &built,
        (&missing, None),
    );
    Ok(Prepared {
        party: built.into_value(),
        document: inbound.document().clone(),
        missing,
        losses,
        person,
    })
}

/// Maps one inbound resource to its party.
pub(crate) async fn build(
    facade: &Facade,
    loaded: &Loaded,
    document: &fhir_types::codec::Value,
    now: &jiff::Timestamp,
) -> Result<Outcome<CanonicalParty>, Refusal> {
    facade
        .translator()
        .run(Direction::ToOpenehr, |terminology| {
            crate::facade::engine::party_inbound(
                loaded.program(),
                loaded.index(),
                document,
                now,
                terminology,
                facade.demographics(),
            )
        })
        .await
        .map_err(|error| {
            Refusal::from(unnamed(document, &error).map_or_else(
                || crate::facade::ingest::refusal::engine_refusal(&error),
                |issue| Refused::new(StatusCode::UNPROCESSABLE_ENTITY, issue),
            ))
        })
}

/// Returns the issue of `document` when `error` is that it built no party and it names
/// nobody, which R4 allows a `Patient`.
///
/// `PARTY.identities` is mandatory (openEHR RM 1.1.0, Demographic IM, the `PARTY` class),
/// and nothing but the sender can name a party.
fn unnamed(document: &fhir_types::codec::Value, error: &EngineError) -> Option<Issue> {
    let kind = document.get("resourceType")?.as_str()?;
    let schema = fhir_types::r4::schema::SCHEMAS.type_named(kind)?;
    let is_unnamed = matches!(error, EngineError::PartyBuild { .. })
        && schema.member("name").is_some()
        && document.get("name").is_none();
    is_unnamed.then(|| {
        Issue::error(IssueType::Required)
            .diagnosing(format!(
                "the record holds nobody without a name, so nothing is stored: send `{kind}.name`"
            ))
            .at(format!("{kind}.name"))
    })
}

/// Returns each element of `document` that `built` does not hold.
pub(crate) async fn missing(
    facade: &Facade,
    loaded: &Loaded,
    document: &fhir_types::codec::Value,
    built: &Outcome<CanonicalParty>,
) -> Result<Vec<Missing>, Refusal> {
    let lookups = (facade.translator(), facade.demographics());
    meaning::not_kept_of_party(lookups, loaded, document, built)
        .await
        .map_err(|error| Refusal::from(crate::facade::ingest::refusal::engine_refusal(&error)))
}

/// Commits the relationships `built` awaits the source of as a second
/// version over `first`, sourced at the party the CDR created, and returns
/// the party and version the create answers with.
///
/// Every relationship a party holds has the party as its source (RM
/// Demographic IM, the `PARTY` class, invariant `Relationships_validity`),
/// and the CDR assigns the uid when it commits the first version.
pub(super) async fn relate(
    loaded: &Loaded,
    (demographic, class): (Demographic<'_>, PartyClass),
    built: &CanonicalParty,
    commit: &CommitContext,
    first: &ObjectVersionId,
) -> Result<(CanonicalParty, ObjectVersionId), Refused> {
    if !built.awaits_source() {
        return Ok((built.clone(), first.clone()));
    }
    let uid = first.versioned_object_id();
    let related = loaded
        .index()
        .source_relationships(built, uid.value(), NAMESPACE)
        .map_err(unbuilt)?;
    let version = commit_party(
        demographic,
        class,
        &related,
        commit,
        Some((uid.value(), first)),
    )
    .await?;
    Ok((related, version))
}

/// A create whose party the CDR committed and whose relationships it refused.
///
/// The create is one interaction (<https://hl7.org/fhir/R4/http.html#create>),
/// so it leaves no party behind: the party is deleted again. No specification
/// governs the compensation: our own design.
#[derive(Debug)]
pub(super) enum Unrelated {
    /// The party was deleted, and the create answers the relationships'
    /// refusal.
    Withdrawn(Refused),
    /// The deletion was refused as well, so the party stands at `version`
    /// without its relationships.
    Stranded {
        /// The refusal of the relationships.
        relating: Refused,
        /// The refusal of the deletion.
        withdrawing: Refused,
        /// The version of the party that stands.
        version: ObjectVersionId,
    },
}

impl Unrelated {
    /// Returns the refusal the create answers with.
    pub(super) fn into_refusal(self, resource_type: &str) -> Refusal {
        match self {
            Self::Withdrawn(relating) => Refusal::from(relating),
            Self::Stranded {
                relating,
                withdrawing,
                version,
            } => {
                let stands = Issue::error(IssueType::Exception).diagnosing(format!(
                    "the {} refused the relationships of the {resource_type} it created as \
                     `{}`, and then refused its deletion: it stands without its relationships. \
                     The issues that follow are the two refusals, in that order",
                    party::LABEL,
                    version.value()
                ));
                let issues = std::iter::once(stands)
                    .chain(relating.issues().iter().cloned())
                    .chain(withdrawing.issues().iter().cloned())
                    .collect();
                Refusal::from(Refused::of(StatusCode::INTERNAL_SERVER_ERROR, issues))
            }
        }
    }
}

/// Deletes the party `first` names after the CDR refused its relationships.
pub(super) async fn withdraw(
    target: (Demographic<'_>, PartyClass),
    first: &ObjectVersionId,
    commit: &CommitContext,
    relating: Refused,
) -> Unrelated {
    match delete_version(target, first, commit).await {
        Ok(()) => Unrelated::Withdrawn(relating),
        Err(withdrawing) => Unrelated::Stranded {
            relating,
            withdrawing,
            version: first.clone(),
        },
    }
}

/// Returns `built` with the relationships it awaits sourced at the party
/// `uid` names.
pub(super) fn sourced(
    loaded: &Loaded,
    built: &CanonicalParty,
    uid: &str,
) -> Result<CanonicalParty, Refusal> {
    loaded
        .index()
        .source_relationships(built, uid, NAMESPACE)
        .map_err(|error| Refusal::from(unbuilt(error)))
}

/// Returns the refusal of a party whose relationships do not build.
pub(super) fn unbuilt(error: openehr_mapping_core::party::PartyError) -> Refused {
    crate::facade::ingest::refusal::engine_refusal(&EngineError::PartyBuild {
        source: Box::new(error),
    })
}

/// Returns the commit headers one party write carries.
fn commit(facade: &Facade, loaded: &Loaded, change: Change) -> Result<CommitContext, Refusal> {
    let system_id = &facade.settings().system_id;
    crate::facade::commit::context(change, system_id, loaded.program().template().id().as_str())
        .map_err(|error| {
            reply::refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                Issue::error(IssueType::Exception)
                    .diagnosing(ferrohealth_server::run::chain(&error)),
            )
        })
}

/// Returns the version a write follows: the one `If-Match` names, under the
/// latest version's object id and creating system, or the latest.
fn preceding(headers: &HeaderMap, latest: &ObjectVersionId) -> Result<ObjectVersionId, Refusal> {
    let Some(value) = headers.get(header::IF_MATCH) else {
        return Ok(latest.clone());
    };
    let unreadable = |detail: String| {
        reply::refusal(
            StatusCode::BAD_REQUEST,
            Issue::error(IssueType::Invalid).diagnosing(detail),
        )
    };
    let text = value
        .to_str()
        .map_err(|_unreadable| unreadable(String::from("the If-Match header is not text")))?;
    let tag = text.trim();
    let tag = tag.strip_prefix("W/").unwrap_or(tag);
    let tag = tag
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(tag);
    let tree = VersionTreeId::new(tag).map_err(|error| {
        unreadable(format!(
            "the If-Match header names no version: {}",
            ferrohealth_server::run::chain(&error)
        ))
    })?;
    Ok(ObjectVersionId::compose(
        &latest.object_id(),
        &latest.creating_system_id(),
        &tree,
    ))
}

/// Returns `refused` as the refusal of a commit the CDR may have stored all the same.
fn unanswered(refused: Refused) -> Refused {
    refused.with_cause(Cause::Unanswered)
}

/// Commits `party`: its first version, or a version over `over`.
///
/// # Errors
///
/// Returns the refusal of the CDR. That of a first version has the cause
/// [`Cause::Unanswered`] when the CDR may have stored it all the same.
pub(super) async fn commit_party(
    demographic: Demographic<'_>,
    class: PartyClass,
    party: &CanonicalParty,
    commit: &CommitContext,
    over: Option<(&str, &ObjectVersionId)>,
) -> Result<ObjectVersionId, Refused> {
    let touch = if over.is_some() {
        crate::cdr::reach::Touch::Updated
    } else {
        crate::cdr::reach::Touch::Created
    };
    crate::cdr::reach::touched(touch, None, crate::cdr::reach::canonical(party.value()));
    macro_rules! write_as {
        ($typed:ty, $create:ident, $created:ident, $update:ident, $updated:ident) => {{
            use openehr_its::rest::generated::demographic::client::$created;
            use openehr_its::rest::generated::demographic::client::$updated;
            let typed: $typed =
                openehr_its::json::from_canonical_value(party.value()).map_err(|error| {
                    Refused::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Issue::error(IssueType::Exception)
                            .diagnosing(format!("the built party does not decode: {error}")),
                    )
                })?;
            match over {
                None => {
                    let Answered { outcome, upstream } = demographic
                        .$create(&typed, commit, Prefer::Minimal)
                        .await
                        .map_err(|error| {
                            let refused = party::client_refusal(&error);
                            if error.may_be_done() {
                                unanswered(refused)
                            } else {
                                refused
                            }
                        })?
                        .answered;
                    match outcome {
                        $created::Created { headers, .. } => party::version_of(
                            stringify!($create),
                            &upstream,
                            headers.etag.as_deref(),
                        )
                        .map_err(unanswered)?,
                        $created::NoContent { headers } => party::version_of(
                            stringify!($create),
                            &upstream,
                            headers.etag.as_deref(),
                        )
                        .map_err(unanswered)?,
                        _ => return Err(party::refused(&upstream).into()),
                    }
                }
                Some((uid, preceding)) => {
                    let Answered { outcome, upstream } = demographic
                        .$update(uid, preceding, &typed, commit, Prefer::Minimal)
                        .await
                        .map_err(|error| party::client_refusal(&error))?
                        .answered;
                    match outcome {
                        $updated::Ok { headers, .. } => party::version_of(
                            stringify!($update),
                            &upstream,
                            headers.etag.as_deref(),
                        )?,
                        $updated::NoContent { headers } => party::version_of(
                            stringify!($update),
                            &upstream,
                            headers.etag.as_deref(),
                        )?,
                        _ => return Err(party::refused(&upstream).into()),
                    }
                }
            }
        }};
    }
    Ok(match class {
        PartyClass::Person => write_as!(
            Person,
            person_create,
            PersonCreateOutcome,
            person_update,
            PersonUpdateOutcome
        ),
        PartyClass::Organisation => write_as!(
            Organisation,
            organisation_create,
            OrganisationCreateOutcome,
            organisation_update,
            OrganisationUpdateOutcome
        ),
        PartyClass::Role => write_as!(
            Role,
            role_create,
            RoleCreateOutcome,
            role_update,
            RoleUpdateOutcome
        ),
    })
}

/// Answers a write from the party it sent, under `version`, as `Prefer`
/// asks (<https://hl7.org/fhir/R4/http.html#return>), once the EHR of
/// `person`, a `Patient`'s, is provisioned through `client`. An
/// `OperationOutcome` names each of `losses`.
async fn respond(
    call: Call<'_>,
    resource_type: &str,
    (written, losses): (&Accepted<'_>, &[Warning]),
    (client, person): (&crate::cdr::CdrClient, Option<identity::person::Person>),
    status: StatusCode,
) -> Result<axum::response::Response, Refusal> {
    let facade = call.cx.facade;
    let version = &written.version;
    if let Some(person) = person {
        party::provision::provision(facade, client, version, &person).await?;
    }
    let headers = [
        Header::location(&party::location(facade, resource_type, version)),
        Header::entity_tag(version.version_tree_id().value()),
    ];
    match media::Prefer::of(call.cx.headers) {
        media::Prefer::Minimal => Ok(reply::minimal(status, &headers)),
        media::Prefer::Outcome => Ok(reply::built(status, &committed(version, losses), &headers)),
        media::Prefer::Representation => {
            let resource = party::render(facade.renders(), written).await?;
            Ok(reply::resource(status, &resource, &headers))
        }
    }
}
