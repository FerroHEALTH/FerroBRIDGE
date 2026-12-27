// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Search over a context that splits an entry into more than one resource:
//! every resource of the searched type is listed once, paged, counted and
//! found by `_id`.

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::facade::search::Limits;
use ferrobridge_server::identity::FhirResourceId;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::Store;
use http::StatusCode;
use std::error::Error;

use ferrobridge_testkit::stubs::terminology;
use wiremock::matchers;
use wiremock::{Mock, MockServer};

use crate::support::translator;

use super::super::Harness;
use super::super::VERSION_ONE;
use super::super::harness_built;
use super::super::harness_translating;
use super::super::settings;
use super::super::stub::mount_read;
use super::OTHER_CONTAINER;
use super::SUBJECT;
use super::get;
use super::link;
use super::matches;
use super::mount_count;
use super::mount_rows;
use super::not_given::told;
use super::row;
use super::rows_mock;

/// The fixture directory whose split context declares a search.
const CREATED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/created");

/// The profile of the context that splits each anatomical location into a
/// Condition of its own.
const SPLIT_PROFILE: &str = "http://example.org/fhir/StructureDefinition/ferrobridge-created-split";

/// Returns a harness over the split context that answers search with
/// `limits`, its subject bound to the suite's EHR.
async fn splitting(limits: Limits) -> Harness {
    splitting_by(CREATED, limits).await
}

/// Returns the harness of [`splitting`] over the split set under `fixtures`.
async fn splitting_by(fixtures: &str, limits: Limits) -> Harness {
    let harness = harness_built(fixtures, settings(), Some(limits)).await;
    let person =
        PersonId::new("http://example.org/fhir", super::PSEUDONYM).expect("a legal person key");
    harness
        .store
        .record_ehr(
            &person,
            &EhrId::new(super::super::EHR_ID).expect("a legal ehr_id"),
        )
        .await
        .expect("the subject records");
    harness
}

/// Returns the composition the Condition with two body sites maps to under
/// the split context.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn two_sites(harness: &Harness) -> serde_json::Value {
    let mut resource: serde_json::Value =
        serde_json::from_str(ferrobridge_testkit::fixtures::R4_CONDITION_PLAIN)
            .expect("the synthetic Condition reads");
    resource["meta"] = serde_json::json!({ "profile": [SPLIT_PROFILE] });
    resource["bodySite"] = serde_json::json!([{ "text": "Left knee" }, { "text": "Right knee" }]);
    let loaded = harness
        .facade
        .programs()
        .by_context("ferrobridge_created_split.context")
        .cloned()
        .expect("the split context compiled");
    let document: fhir_types::codec::Value =
        serde_json::from_value(resource).expect("the Condition reads as a document");
    ferrobridge_server::facade::engine::inbound(
        loaded.program(),
        loaded.index(),
        &document,
        "2026-09-15T09:00:00Z",
        &settings(),
        &fhirconnect::engine::terminology::NoTerminology,
        &fhirconnect::engine::demographics::IssuerDemographics::new(crate::facade::BASE_URL)
            .expect("the test base issues identities"),
    )
    .expect("the Condition maps")
    .into_value()
    .into_value()
}

/// Returns the first `bodySite.text` of each matched resource, in order.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn sites(body: &serde_json::Value) -> Vec<&str> {
    matches(body)
        .iter()
        .filter_map(|entry| entry["resource"]["bodySite"][0]["text"].as_str())
        .collect()
}

/// Returns the id of each matched resource, in order.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn ids(body: &serde_json::Value) -> Vec<String> {
    matches(body)
        .iter()
        .filter_map(|entry| entry["resource"]["id"].as_str().map(str::to_owned))
        .collect()
}

#[tokio::test]
async fn a_split_entry_lists_every_resource_it_answers_once() -> Result<(), Box<dyn Error>> {
    // HierarchyMappings.adoc §split: each occurrence is a resource of its own,
    // and R4 search.html §3.1.1: each matching resource is in the searchset.
    let harness = splitting(Limits::default()).await;
    let composition = two_sites(&harness);
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    let (status, body) = get(&harness, &format!("Condition?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(vec!["Left knee", "Right knee"], sites(&body));
    let found = ids(&body);
    assert_eq!(2, found.len());
    assert_ne!(found.first(), found.get(1), "each resource has its own id");
    assert_eq!(Some(2), body["total"].as_u64());
    Ok(())
}

#[tokio::test]
async fn a_page_ends_inside_a_split_entry_and_the_next_page_resumes_there()
-> Result<(), Box<dyn Error>> {
    // R4 search.html §3.1.1.5.3: a page holds no more than `_count`
    // resources, so the further occurrence opens the next page.
    let harness = splitting(Limits::default()).await;
    let composition = two_sites(&harness);
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    mount_count(&harness.cdr, std::slice::from_ref(&composition)).await;
    let (status, first) = get(
        &harness,
        &format!("Condition?patient={SUBJECT}&_count=1&_total=accurate"),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{first}");
    assert_eq!(vec!["Left knee"], sites(&first));
    assert_eq!(
        Some(2),
        first["total"].as_u64(),
        "the total counts every resource the split answers"
    );
    let next = link(&first, "next").ok_or("the first page links the next")?;
    let path = next
        .strip_prefix("http://ferrobridge.invalid/fhir/")
        .ok_or("the next link is under the base")?;
    let (status, second) = get(&harness, path).await?;
    assert_eq!(StatusCode::OK, status, "{second}");
    assert_eq!(vec!["Right knee"], sites(&second));
    assert!(link(&second, "next").is_none(), "{second}");
    Ok(())
}

#[tokio::test]
async fn a_count_over_split_entries_records_no_identity() -> Result<(), Box<dyn Error>> {
    // R4 search.html §3.1.1.5.8: _summary=count returns "just a count of the
    // matching resources", so counting the resources a split answers maps the
    // entry and records none of their ids.
    let listing = splitting(Limits::default()).await;
    let composition = two_sites(&listing);
    mount_rows(&listing.cdr, &[row(VERSION_ONE, &composition)]).await;
    let (_, listed) = get(&listing, &format!("Condition?patient={SUBJECT}")).await?;
    let found = ids(&listed);
    assert_eq!(2, found.len(), "{listed}");
    let counting = splitting(Limits::default()).await;
    let composition = two_sites(&counting);
    mount_rows(&counting.cdr, &[row(VERSION_ONE, &composition)]).await;
    let (status, body) = get(
        &counting,
        &format!("Condition?patient={SUBJECT}&_summary=count"),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some(2), body["total"].as_u64(), "{body}");
    for id in &found {
        let id = FhirResourceId::new(id)?;
        assert!(
            counting.store.binding_of("Condition", &id).await?.is_none(),
            "the count recorded {id}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_id_that_names_a_created_resource_answers_it_alone() -> Result<(), Box<dyn Error>> {
    // R4 search.html §3.2.1.5.1: `_id` matches the logical id of the resource.
    let harness = splitting(Limits::default()).await;
    let composition = two_sites(&harness);
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    let (_, listed) = get(&harness, &format!("Condition?patient={SUBJECT}")).await?;
    let found = ids(&listed);
    let [parent, created] = found.as_slice() else {
        return Err(format!("two resources were listed: {listed}").into());
    };
    let (status, body) = get(&harness, &format!("Condition?_id={created}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(vec![created.clone()], ids(&body));
    assert_eq!(vec!["Right knee"], sites(&body));
    let (status, body) = get(&harness, &format!("Condition?_id={parent}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(vec![parent.clone()], ids(&body));
    Ok(())
}

/// The concept map the translating copy of the split model names on the
/// problem name. `example.org` is reserved for examples (RFC 6761 §6.5).
const CONCEPT_MAP: &str = "http://example.org/fhir/ConceptMap/ferrobridge-created-problems";

/// Writes the split context and its search into a temporary tree, with what
/// `change` makes of its model.
fn split_fixtures(
    change: impl FnOnce(&str) -> String,
) -> Result<tempfile::TempDir, Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    for name in [
        "ferrobridge_created_split.context.yml",
        "ferrobridge_created_split.search.yml",
    ] {
        std::fs::copy(
            std::path::Path::new(CREATED).join(name),
            root.path().join(name),
        )?;
    }
    let model = "ferrobridge_created_split.yml";
    let text = std::fs::read_to_string(std::path::Path::new(CREATED).join(model))?;
    std::fs::write(root.path().join(model), change(&text))?;
    Ok(root)
}

/// Writes the split set, the model's problem name translated through
/// [`CONCEPT_MAP`].
fn translating_fixtures() -> Result<tempfile::TempDir, Box<dyn Error>> {
    let problem = "      openehr: \"$archetype/data[at0001]/items[at0002]\"\n      type: \"CODEABLECONCEPT\"\n";
    split_fixtures(|model| {
        assert!(
            model.contains(problem),
            "the split model maps the problem name"
        );
        let translated = format!("{problem}    conceptmap: \"{CONCEPT_MAP}\"\n");
        model.replacen(problem, &translated, 1)
    })
}

#[tokio::test]
async fn a_code_shared_by_the_entries_of_a_page_and_its_total_is_translated_once()
-> Result<(), Box<dyn Error>> {
    // NOTE: no specification governs this: our own design; one request
    // translates a code its page and its total share through one session.
    let composition = two_sites(&splitting(Limits::default()).await);
    let terminology = MockServer::start().await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/r4/ConceptMap/$translate"))
        .respond_with(terminology::translate(
            "equivalent",
            "http://example.org/fhir/CodeSystem/synthetic-problems",
            "SYN-001",
            "Synthetic problem one",
        ))
        .mount(&terminology)
        .await;
    let fixtures = translating_fixtures()?;
    let harness = harness_translating(
        fixtures.path().to_str().ok_or("a UTF-8 temporary path")?,
        Limits::default(),
        translator(&terminology)?,
    )
    .await;
    let person = PersonId::new("http://example.org/fhir", super::PSEUDONYM)?;
    harness
        .store
        .record_ehr(&person, &EhrId::new(super::super::EHR_ID)?)
        .await?;
    let second = format!("{OTHER_CONTAINER}::ferrobridge.test::1");
    mount_rows(
        &harness.cdr,
        &[row(VERSION_ONE, &composition), row(&second, &composition)],
    )
    .await;

    let (status, body) = get(
        &harness,
        &format!("Condition?patient={SUBJECT}&_count=1&_total=accurate"),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(1, matches(&body).len(), "{body}");
    assert_eq!(Some(4), body["total"].as_u64(), "{body}");
    let calls = terminology
        .received_requests()
        .await
        .ok_or("the terminology stub records requests")?
        .len();
    assert_eq!(
        1, calls,
        "the page and the total render three entries and translate their one code once"
    );

    let (status, body) = get(
        &harness,
        &format!("Condition?patient={SUBJECT}&_count=1&_total=accurate"),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let calls = terminology
        .received_requests()
        .await
        .ok_or("the terminology stub records requests")?
        .len();
    assert_eq!(2, calls, "nothing is kept past the request");
    Ok(())
}

/// A row of our own, which gives each qualifier of the problem to the whole
/// `Condition`. The template lets the qualifier repeat.
///
/// No shipped set has such a row beside a split
/// (`one_place::no_shipped_set_gives_several_nodes_to_one_resource`), so the case
/// below runs over a mapping that a site could write.
const QUALIFIER_ROW: &str = r#"
  - name: "qualifier"
    unidirectional: "openEHR->fhir"
    with:
      fhir: "$resource"
      openehr: "$archetype/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]"
    followedBy:
      mappings:
        - name: "significance"
          with:
            fhir: "category.text"
            openehr: "items[at0063]"
"#;

/// Returns `composition` with one qualifier of its problem for each of
/// `significances`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn qualified(
    composition: &serde_json::Value,
    significances: &[&str],
) -> Result<serde_json::Value, Box<dyn Error>> {
    let mut composition = composition.clone();
    let items = composition
        .pointer_mut("/content/0/data/items")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("the problem has items")?;
    let archetype = "openEHR-EHR-CLUSTER.problem_qualifier.v2";
    items.extend(significances.iter().map(|significance| {
        serde_json::json!({
            "_type": "CLUSTER",
            "name": {"_type": "DV_TEXT", "value": "Problem qualifier"},
            "archetype_details": {
                "_type": "ARCHETYPED",
                "archetype_id": {"_type": "ARCHETYPE_ID", "value": archetype},
                "rm_version": "1.1.0"
            },
            "archetype_node_id": archetype,
            "items": [{
                "_type": "ELEMENT",
                "name": {"_type": "DV_TEXT", "value": "Problem significance"},
                "archetype_node_id": "at0063",
                "value": {
                    "_type": "DV_CODED_TEXT",
                    "value": significance,
                    "defining_code": {
                        "_type": "CODE_PHRASE",
                        "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "local"},
                        "code_string": "at0064"
                    }
                }
            }]
        })
    }));
    Ok(composition)
}

#[tokio::test]
async fn a_split_entry_that_cannot_be_given_is_named_by_the_id_of_each_of_its_resources()
-> Result<(), Box<dyn Error>> {
    let fixtures = split_fixtures(|model| format!("{model}{QUALIFIER_ROW}"))?;
    let path = fixtures.path().to_str().ok_or("a UTF-8 temporary path")?;
    let harness = splitting_by(path, Limits::default()).await;
    let sided = two_sites(&harness);
    let programs = harness.facade.programs();
    let split = programs
        .by_context("ferrobridge_created_split.context")
        .ok_or("the split context compiled")?;
    let place = "ferrobridge_created_split.context: qualifier gives several ";
    let found = crate::one_place::crowded(split.program());
    assert!(
        found.iter().any(|one| one.starts_with(place)),
        "the list of the shipped sets would name this mapping: {found:?}"
    );

    // With one qualifier the problem gives a Condition for each of its two sites.
    let one = qualified(&sided, &["Principal"])?;
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &one)]).await;
    let (status, body) = get(&harness, &format!("Condition?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(vec!["Left knee", "Right knee"], sites(&body), "{body}");
    for entry in matches(&body) {
        assert_eq!("Principal", entry["resource"]["category"][0]["text"]);
    }
    let every = ids(&body);
    assert_eq!(2, every.len(), "{body}");

    // With two, nothing says which one holds, and neither Condition is given.
    let two = qualified(&sided, &["Principal", "Secondary"])?;
    // Ahead of the rows above, whose priority is 5.
    rows_mock(&[row(VERSION_ONE, &two)])
        .with_priority(4)
        .mount(&harness.cdr)
        .await;
    mount_read(&harness.cdr, VERSION_ONE, &two).await;
    let (status, body) = get(&harness, &format!("Condition?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert!(matches(&body).is_empty(), "neither of the two: {body}");
    assert_eq!(1, told(&body).len(), "{body}");
    assert_eq!(1, body["total"], "the entry counts as one: {body}");

    for id in &every {
        let named = format!("Condition/{id}");
        let search = format!("Condition?_id={id}");
        let (status, body) = get(&harness, &search).await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        assert!(matches(&body).is_empty(), "{body}");
        assert_eq!(1, body["total"], "{body}");
        let issues = told(&body);
        let [issue] = issues.as_slice() else {
            return Err(format!("the entry is named: {body}").into());
        };
        let words = issue["diagnostics"].as_str().ok_or("words")?;
        assert!(words.starts_with(&named), "{words}");
        assert!(words.contains("problem_qualifier.v2"), "{words}");
        for value in ["Principal", "Secondary", "knee"] {
            assert!(!body.to_string().contains(value), "{body}");
        }

        let (status, body) = get(&harness, &format!("{search}&_summary=count")).await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        assert_eq!(1, body["total"], "{body}");

        let (status, read) = get(&harness, &named).await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{read}");
        let said = words
            .strip_suffix(". The total of the search counts the entry as one")
            .ok_or("the warning says how the total counts the entry")?;
        assert_eq!(said, read["issue"][0]["diagnostics"], "{read}");
    }

    let (status, body) = get(&harness, &format!("Condition?_id={}", every.join(","))).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(1, body["total"], "{body}");
    let issues = told(&body);
    let [issue] = issues.as_slice() else {
        return Err(format!("the entry is named once: {body}").into());
    };
    let words = issue["diagnostics"].as_str().ok_or("words")?;
    assert!(every.iter().all(|id| words.contains(id)), "{words}");

    // No resource has two ids, so this search asks for none of the entry.
    let (status, body) = get(&harness, &format!("Condition?_id={}", every.join("&_id="))).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(0, body["total"], "{body}");
    assert!(told(&body).is_empty(), "{body}");
    Ok(())
}
