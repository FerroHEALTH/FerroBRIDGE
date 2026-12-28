// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party search through the facade against the reference CDR, which
//! serves Cadasto's experimental AQL demographic extension, behind the
//! `FERROBRIDGE_E2E` gate.
//!
//! The parties are created through the facade over the ITS-REST 1.1.0
//! Demographic API, DEVELOPMENT, and then found again by `identifier`,
//! `name`, `_id` and `_count` with queries rooted at `PERSON`,
//! `ORGANISATION` and `ROLE`. The reference CDR serves every demographic
//! root, so a search configured over `GROUP`, `AGENT` or `PARTY_RELATIONSHIP`
//! answers a searchset; the `501 not-supported` of a CDR that refuses a root
//! is held against a stub CDR in `facade::search::party`. The R4 search rules each
//! case encodes are cited on the case
//! (<https://hl7.org/fhir/R4/search.html>). No specification governs a party
//! search beyond them: our own design.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::Settings;
use ferrobridge_server::facade::programs;
use ferrobridge_server::facade::search::identifier::IdentifierSearch;
use ferrobridge_server::facade::search::party::NameSearch;
use ferrobridge_server::facade::search::party::PartyQueries;
use ferrobridge_server::facade::search::party::PartySearch;
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::identity::store::Store;
use ferrobridge_testkit::containers;
use ferrobridge_testkit::containers::Cdr;
use ferrobridge_testkit::fixtures;
use http::Request;
use http::StatusCode;

use crate::facade_demographic_e2e::with_body;
use crate::facade_e2e::app;
use crate::facade_e2e::call;
use crate::facade_e2e::upload_published;

/// The demographic fixture mapping set.
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/fixtures_demographic");

/// The base URL the facade writes into its links.
const BASE_URL: &str = "http://ferrobridge.invalid/fhir";

/// The identifier system the synthetic practitioner, organization and role
/// carry.
const SYSTEM: &str = "http://example.org/fhir/sid/synthetic";

/// The identifier value the two synthetic patients share, each in a system of
/// its own, so the identity source gives each its own pseudonym.
const PATIENT_IDENTIFIER: &str = "SYN-PAT-0001";

/// The identifier of the synthetic practitioner.
const PRACTITIONER_IDENTIFIER: &str = "SYN-PRA-0001";

/// The identifier of the synthetic organization.
const ORGANIZATION_IDENTIFIER: &str = "SYN-ORG-0001";

/// The identifier of the synthetic practitioner role.
const ROLE_IDENTIFIER: &str = "SYN-ROL-0001";

/// The resource types the fixture set serves, with the class each is rooted
/// at.
const SEARCHED: [(&str, &str); 4] = [
    ("Patient", "PERSON"),
    ("Practitioner", "PERSON"),
    ("Organization", "ORGANISATION"),
    ("PractitionerRole", "ROLE"),
];

/// Returns the identifier query rooted at `class`, over the details
/// identifier of the testkit's party templates.
fn query_of(class: &str) -> String {
    format!(
        "SELECT p/uid/value FROM {class} p WHERE p/details[at0001]/items[at0002]/value/id = \
         $identifier ORDER BY p/uid/value ASC"
    )
}

/// Returns the name query rooted at `class`, comparing the identity name with
/// the three case variants of the value as prefix patterns.
fn name_query_of(class: &str) -> String {
    format!(
        "SELECT p/uid/value FROM {class} p WHERE \
         p/identities[at0003]/details[at0004]/items[at0005]/value/value LIKE $name OR \
         p/identities[at0003]/details[at0004]/items[at0005]/value/value LIKE $name_lower OR \
         p/identities[at0003]/details[at0004]/items[at0005]/value/value LIKE $name_capitalised \
         ORDER BY p/uid/value ASC"
    )
}

/// Returns the search of every `(type, class)` pair, with a `name` query on
/// `Patient` and `Practitioner`, the two R4 types of this search that define
/// `name` over a person (<https://hl7.org/fhir/R4/patient.html#search>).
fn searching(types: &[(&str, &str)]) -> Result<PartySearch, Box<dyn Error>> {
    let mut queries = BTreeMap::new();
    for &(resource_type, class) in types {
        let name = matches!(resource_type, "Patient" | "Practitioner")
            .then(|| NameSearch::new(&name_query_of(class)))
            .transpose()?;
        let identifier = IdentifierSearch::new(&query_of(class), None)?;
        queries.insert(
            String::from(resource_type),
            PartyQueries::new(Some(identifier), name),
        );
    }
    Ok(PartySearch::new(queries))
}

/// Starts the reference CDR and uploads the testkit's party templates.
async fn started() -> Result<Cdr, Box<dyn Error>> {
    let cdr = containers::cdr().await?;
    for opt in [
        fixtures::PERSON_OPT,
        fixtures::ORGANISATION_OPT,
        fixtures::ROLE_OPT,
    ] {
        upload_published(cdr.base_url(), opt).await?;
    }
    Ok(cdr)
}

/// Returns the stub identity source and a facade over `cdr` asking it,
/// searching as `search` configures.
async fn facade_over(
    cdr: &Cdr,
    search: PartySearch,
) -> Result<(wiremock::MockServer, Arc<Facade>), Box<dyn Error>> {
    let client = CdrClient::new(&CdrConfig::new(cdr.base_url().parse()?).with_demographic(true))?;
    let set = programs::read_set(std::path::Path::new(FIXTURES))?;
    let templates = programs::fetch_templates(std::slice::from_ref(&set), &client, None).await?;
    let compiled = programs::compile_sets(std::slice::from_ref(&set), &templates)?;
    programs::check_parties(&compiled, true)?;
    programs::check_party_search(&compiled, Some(&search))?;
    let store: Arc<dyn Store> = Arc::new(MemoryStore::default());
    let (pix, subject) = crate::support::per_identifier(&[]).await;
    let settings = Settings {
        base_url: String::from(BASE_URL),
        ehr_policy: Policy::Existing,
        subject,
        system_id: String::from("ferrobridge.e2e"),
        language: String::from("en"),
        territory: String::from("GB"),
        ehr_status_system: None,
        custodian: crate::facade::custodian(),
    };
    Ok((
        pix,
        Arc::new(Facade::new(compiled, store, client, settings).with_party_search(Some(search))),
    ))
}

/// Returns a `Patient` or `Practitioner` carrying `identifier` in `system`
/// and `name`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn person(resource_type: &str, system: &str, identifier: &str, name: &str) -> serde_json::Value {
    serde_json::json!({
        "resourceType": resource_type,
        "identifier": [{"system": system, "value": identifier}],
        "name": [{"text": name}]
    })
}

/// Creates `body` through the facade and returns the id it was given.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn create(facade: &Arc<Facade>, body: &serde_json::Value) -> Result<String, Box<dyn Error>> {
    let resource_type = body["resourceType"].as_str().ok_or("a resource type")?;
    let created = call(
        app(facade),
        with_body(
            http::Method::POST,
            &format!("/fhir/{resource_type}"),
            body,
            None,
        )?,
    )
    .await?;
    assert_eq!(
        StatusCode::CREATED,
        created.0,
        "{resource_type}: {}",
        created.1
    );
    Ok(created.1["id"]
        .as_str()
        .ok_or("the created resource carries an id")?
        .to_owned())
}

/// Sends `GET /fhir/{path}`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn get(
    facade: &Arc<Facade>,
    path: &str,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    call(
        app(facade),
        Request::get(format!("/fhir/{path}")).body(Body::empty())?,
    )
    .await
}

/// Runs a search that has to succeed and returns its searchset.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn searchset(facade: &Arc<Facade>, path: &str) -> Result<serde_json::Value, Box<dyn Error>> {
    let (status, body) = get(facade, path).await?;
    assert_eq!(StatusCode::OK, status, "{path}: {body}");
    assert_eq!(body["type"], "searchset", "{path}: {body}");
    Ok(body)
}

/// Returns the `(type, id)` of every entry of `searchset`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn found(searchset: &serde_json::Value) -> BTreeSet<(String, String)> {
    searchset["entry"].as_array().map_or_default(|entries| {
        entries
            .iter()
            .map(|entry| {
                (
                    entry["resource"]["resourceType"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    entry["resource"]["id"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                )
            })
            .collect()
    })
}

/// Returns the set holding `id` of `resource_type` for each of `ids`.
fn of(resource_type: &str, ids: &[&str]) -> BTreeSet<(String, String)> {
    ids.iter()
        .map(|id| (String::from(resource_type), String::from(*id)))
        .collect()
}

/// Returns the path of the `next` link of `searchset`, if it has one.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn next_of(searchset: &serde_json::Value) -> Option<String> {
    searchset["link"]
        .as_array()?
        .iter()
        .find(|link| link["relation"] == "next")?["url"]
        .as_str()?
        .strip_prefix(BASE_URL)
        .map(|path| path.trim_start_matches('/').to_owned())
}

/// The ids of the parties the search test creates.
struct Seeded {
    /// The first patient, `Alpha Synthetic`.
    alpha: String,
    /// The second patient, `Bravo Synthetic`, sharing the first one's
    /// identifier.
    bravo: String,
    /// The practitioner, `Charlie Synthetic`.
    charlie: String,
    /// The organization.
    organization: String,
    /// The practitioner role, whose practitioner is `charlie`.
    role: String,
}

/// Creates the synthetic parties through the facade.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn seed(facade: &Arc<Facade>) -> Result<Seeded, Box<dyn Error>> {
    let alpha = create(
        facade,
        &person(
            "Patient",
            crate::support::SOURCE_DOMAIN,
            PATIENT_IDENTIFIER,
            "Alpha Synthetic",
        ),
    )
    .await?;
    let bravo = create(
        facade,
        &person(
            "Patient",
            crate::support::PATIENT_SYSTEM,
            PATIENT_IDENTIFIER,
            "Bravo Synthetic",
        ),
    )
    .await?;
    let charlie = create(
        facade,
        &person(
            "Practitioner",
            SYSTEM,
            PRACTITIONER_IDENTIFIER,
            "Charlie Synthetic",
        ),
    )
    .await?;
    let organization = create(
        facade,
        &serde_json::json!({
            "resourceType": "Organization",
            "identifier": [{"system": SYSTEM, "value": ORGANIZATION_IDENTIFIER}],
            "name": "Delta Synthetic"
        }),
    )
    .await?;
    let role = create(
        facade,
        &serde_json::json!({
            "resourceType": "PractitionerRole",
            "identifier": [{"system": SYSTEM, "value": ROLE_IDENTIFIER}],
            "code": [{"text": "Echo Synthetic"}],
            "practitioner": {"reference": format!("Practitioner/{charlie}")}
        }),
    )
    .await?;
    Ok(Seeded {
        alpha,
        bravo,
        charlie,
        organization,
        role,
    })
}

#[tokio::test]
async fn the_party_searches_find_the_parties_the_reference_cdr_holds() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = started().await?;
    let (_pix, facade) = facade_over(&cdr, searching(&SEARCHED)?).await?;
    let Seeded {
        alpha,
        bravo,
        charlie,
        organization,
        role,
    } = seed(&facade).await?;

    // NOTE: R4 search.html §3.1.1.4.10, a bare token value matches whatever the
    // system, so both patients carrying the value are found.
    for (path, expected) in [
        (
            format!("Patient?identifier={PATIENT_IDENTIFIER}"),
            of("Patient", &[&alpha, &bravo]),
        ),
        (
            format!("Practitioner?identifier={PRACTITIONER_IDENTIFIER}"),
            of("Practitioner", &[&charlie]),
        ),
        (
            format!("Organization?identifier={ORGANIZATION_IDENTIFIER}"),
            of("Organization", &[&organization]),
        ),
        (
            format!("PractitionerRole?identifier={ROLE_IDENTIFIER}"),
            of("PractitionerRole", &[&role]),
        ),
        (
            String::from("Patient?identifier=SYN-NONE-0001"),
            BTreeSet::new(),
        ),
    ] {
        let body = searchset(&facade, &path).await?;
        assert_eq!(expected, found(&body), "{path}: {body}");
    }

    // NOTE: R4 search.html §3.1.1.4.8, a string matches a name that starts with
    // the value after both are normalized by case.
    for (path, expected) in [
        (String::from("Patient?name=alpha"), of("Patient", &[&alpha])),
        (String::from("Patient?name=BRAVO"), of("Patient", &[&bravo])),
        (
            String::from("Practitioner?name=Charlie%20Syn"),
            of("Practitioner", &[&charlie]),
        ),
        (String::from("Patient?name=zulu"), BTreeSet::new()),
    ] {
        let body = searchset(&facade, &path).await?;
        assert_eq!(expected, found(&body), "{path}: {body}");
    }

    for (resource_type, id) in [
        ("Patient", &alpha),
        ("Practitioner", &charlie),
        ("Organization", &organization),
        ("PractitionerRole", &role),
    ] {
        let path = format!("{resource_type}?_id={id}");
        let body = searchset(&facade, &path).await?;
        assert_eq!(of(resource_type, &[id]), found(&body), "{path}: {body}");
    }

    // NOTE: R4 search.html §3.1.1.5.3, `_count=0` is treated as `_summary=count`,
    // so the searchset carries the total and no entry.
    let counted = searchset(
        &facade,
        &format!("Patient?identifier={PATIENT_IDENTIFIER}&_count=0"),
    )
    .await?;
    assert_eq!(counted["total"], 2, "{counted}");
    assert!(found(&counted).is_empty(), "{counted}");

    let first = searchset(
        &facade,
        &format!("Patient?identifier={PATIENT_IDENTIFIER}&_count=1"),
    )
    .await?;
    assert_eq!(found(&first).len(), 1, "{first}");
    let next = next_of(&first).ok_or("the first page links the next one")?;
    let second = searchset(&facade, &next).await?;
    assert_eq!(found(&second).len(), 1, "{second}");
    assert_eq!(next_of(&second), None, "{second}");
    let paged: BTreeSet<_> = found(&first).union(&found(&second)).cloned().collect();
    assert_eq!(of("Patient", &[&alpha, &bravo]), paged);

    let deleted = call(
        app(&facade),
        Request::delete(format!("/fhir/Patient/{bravo}")).body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::NO_CONTENT, deleted.0, "{}", deleted.1);
    let after = searchset(&facade, &format!("Patient?identifier={PATIENT_IDENTIFIER}")).await?;
    assert_eq!(of("Patient", &[&alpha]), found(&after), "{after}");
    Ok(())
}

/// R4 search.html §3.1.1.1: the reference CDR serves a query rooted at
/// `GROUP`, `AGENT` or `PARTY_RELATIONSHIP`, so a search configured over one
/// answers a searchset, empty here since no party of that class carries the
/// identifier.
#[tokio::test]
async fn a_search_over_every_other_root_answers_a_searchset() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = started().await?;
    for class in ["GROUP", "AGENT", "PARTY_RELATIONSHIP"] {
        let (_pix, facade) = facade_over(&cdr, searching(&[("Organization", class)])?).await?;
        let body = searchset(
            &facade,
            &format!("Organization?identifier={ORGANIZATION_IDENTIFIER}"),
        )
        .await?;
        assert!(found(&body).is_empty(), "{class}: {body}");
    }
    Ok(())
}

/// The searches for a `Patient` that the book gives.
const BOOK: &str = include_str!("../../../../website/book/src/operate/configuration.md");

/// Returns the search for a `Patient` of the example in the book.
fn of_the_book() -> Result<PartySearch, Box<dyn Error>> {
    let (_, example) = BOOK
        .split_once("[facade.party_search.types.Patient]\n")
        .ok_or("the book gives the search")?;
    let (example, _) = example.split_once("```").ok_or("the example ends")?;
    let queries: BTreeMap<String, String> = toml::from_str(example)?;
    let query = |name: &str| queries.get(name).map(String::as_str).ok_or("a query");
    let identifier = IdentifierSearch::new(query("query")?, Some(query("system_query")?))?;
    let name = NameSearch::new(query("name_query")?)?;
    Ok(PartySearch::new(BTreeMap::from([(
        String::from("Patient"),
        PartyQueries::new(Some(identifier), Some(name)),
    )])))
}

/// The queries of the book find a patient of the shipped mappings by the number and its system,
/// by the number alone and by the name, and nobody by the number with the system of another one
/// (#3551).
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_queries_of_the_book_find_a_patient_of_the_shipped_mappings()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let identity = wiremock::MockServer::start().await;
    let facade = crate::facade_party_meaning::facade_over(cdr.base_url(), &identity).await?;
    let facade = Arc::into_inner(facade).ok_or("nobody else holds the facade")?;
    let facade = Arc::new(facade.with_party_search(Some(of_the_book()?)));
    let (own, other) = (crate::support::SOURCE_DOMAIN, SYSTEM);
    let number = |system: &str, value: &str| {
        serde_json::json!({
            "type": {"coding": [{
                "system": "http://terminology.hl7.org/CodeSystem/v2-0203",
                "code": "NI"
            }]},
            "system": system,
            "value": value
        })
    };
    let patient = crate::facade_party_meaning::party(
        "Patient",
        &serde_json::json!({
            "identifier": [number(own, "SYN-0001"), number(other, "SYN-0002")],
            "name": [{"text": "Sanne Wolderink", "family": "Wolderink", "given": ["Sanne"]}]
        }),
    );
    let id = create(&facade, &patient).await?;
    for (path, is_found) in [
        (format!("Patient?identifier={own}%7CSYN-0001"), true),
        (format!("Patient?identifier={other}%7CSYN-0002"), true),
        (String::from("Patient?identifier=SYN-0001"), true),
        (String::from("Patient?name=sanne"), true),
        (format!("Patient?identifier={own}%7CSYN-0002"), false),
        (format!("Patient?identifier={own}%7CSYN-0003"), false),
    ] {
        let body = searchset(&facade, &path).await?;
        let expected = if is_found {
            of("Patient", &[&id])
        } else {
            BTreeSet::new()
        };
        assert_eq!(expected, found(&body), "{path}: {body}");
    }
    Ok(())
}
