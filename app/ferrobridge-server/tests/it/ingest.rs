// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ingest service, driven with no HTTP request at all.
//!
//! Every case hands the service a Bundle value and reads the typed result,
//! over the same `wiremock` CDR the facade suite stubs, so the two rules for
//! an entry no program maps are asserted at the seam a non-HTTP face calls.

use crate::facade::EHR_ID;
use crate::facade::client;
use crate::facade::ehr_body;
use crate::facade::handle;
use crate::facade::settings;
use crate::facade::stub::Echo;
use crate::facade::stub::mount_echo;
use ferrobridge_server::cdr::ids::ContributionUid;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::ingest::Commit;
use ferrobridge_server::facade::ingest::EntryOutcome;
use ferrobridge_server::facade::ingest::Ingested;
use ferrobridge_server::facade::ingest::Provenance;
use ferrobridge_server::facade::ingest::SkipReason;
use ferrobridge_server::facade::ingest::UnmappedEntries;
use ferrobridge_server::facade::outcome::IssueType;
use ferrobridge_server::facade::programs;
use ferrobridge_server::identity::message::MessageKey;
use ferrobridge_server::identity::message::MessageSender;
use ferrobridge_server::identity::store::MemoryStore;
use fhirconnect::engine::origin::MessageControlId;
use fhirconnect::engine::origin::MessageType;
use fhirconnect::engine::origin::SourceItem;
use http::StatusCode;
use std::error::Error;
use std::sync::Arc;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

/// The mapping set this suite loads: one Observation context.
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/ingest_fixtures");

/// The profile the Observation context claims.
const PROFILE: &str = "http://example.org/fhir/StructureDefinition/ferrobridge-ingest-observation";

/// The contribution the stub CDR answers a commit with.
const CONTRIBUTION: &str = "7b0a4c2e-0000-4000-8000-00000000000c";

/// The version container the stub CDR's commit produces.
pub(crate) const CONTAINER: &str = "3c9d6a70-0000-4000-8000-00000000000e";

/// The version the stub CDR's commit produces.
const VERSION: &str = "3c9d6a70-0000-4000-8000-00000000000e::ferrobridge.test::1";

/// The containers the stub CDR hands out, in commit order.
pub(crate) const CONTAINERS: &[&str] = &[
    CONTAINER,
    "3c9d6a70-0000-4000-8000-000000000010",
    "3c9d6a70-0000-4000-8000-000000000011",
];

/// The control id of the synthetic message the Bundle stands for.
const CONTROL_ID: &str = "MSG-0001";

/// Returns the provenance of the synthetic `ORU^R01` message.
pub(crate) fn message() -> Provenance {
    numbered(CONTROL_ID, &[1])
}

/// Returns the provenance of the `ORU^R01` message `control_id` whose content
/// has `digest`.
pub(crate) fn numbered(control_id: &str, digest: &[u8]) -> Provenance {
    let sender = MessageSender {
        application: "LAB",
        facility: "NORTHLAB",
        device: None,
    };
    Provenance::Message {
        item: SourceItem::message(
            MessageControlId::new(control_id).expect("a non-empty control id"),
            MessageType::new("ORU^R01").expect("a non-empty message type"),
        ),
        key: MessageKey::new("ORU^R01", sender, control_id, digest).expect("a legal key"),
    }
}

/// Returns a facade over the Observation mapping set and a stub CDR that
/// serves its template, resolves the EHR and takes a contribution.
pub(crate) async fn facade() -> Result<(MockServer, Facade), Box<dyn Error>> {
    facade_answering(Echo::Sent).await
}

/// Returns the facade of [`facade`] over a CDR that lists what it committed
/// as `echo` says.
async fn facade_answering(echo: Echo) -> Result<(MockServer, Facade), Box<dyn Error>> {
    facade_over(
        std::path::Path::new(FIXTURES),
        (
            "ferrobridge.diagnose.v1",
            ferrobridge_testkit::fixtures::DIAGNOSE_OPT,
        ),
        echo,
    )
    .await
}

/// Returns a facade over the mapping set in `directory` and a stub CDR that
/// serves the template `opt` as `template`, and answers as [`facade_answering`]
/// says.
pub(crate) async fn facade_over(
    directory: &std::path::Path,
    (template, opt): (&str, &str),
    echo: Echo,
) -> Result<(MockServer, Facade), Box<dyn Error>> {
    let cdr = MockServer::start().await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/definition/template/adl1.4/{template}"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Content-Type", "application/xml")
                .set_body_string(opt),
        )
        .mount(&cdr)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .respond_with(ResponseTemplate::new(200).set_body_string(ehr_body()))
        .mount(&cdr)
        .await;
    mount_echo(&cdr, CONTAINERS, echo).await;
    let set = programs::read_set(directory)?;
    let templates =
        programs::fetch_templates(std::slice::from_ref(&set), &client(&cdr), None).await?;
    let compiled = programs::compile_sets(std::slice::from_ref(&set), &templates)?;
    crate::conform::checked(&cdr, &compiled).await;
    let store = Arc::new(MemoryStore::default());
    let facade_settings = crate::support::served_identity(&cdr, settings()).await;
    let facade = Facade::new(compiled, handle(&store), client(&cdr), facade_settings);
    Ok((cdr, facade))
}

/// Returns the synthetic Observation, claiming [`PROFILE`].
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn observation() -> serde_json::Value {
    let mut resource: serde_json::Value =
        serde_json::from_str(ferrobridge_testkit::fixtures::R4_OBSERVATION)
            .expect("the synthetic Observation reads");
    resource["meta"] = serde_json::json!({ "profile": [PROFILE] });
    resource
}

/// Returns a Bundle of a Patient, a Practitioner and `observation`, in that
/// order, the shape a message face builds beside the resources it commits.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn bundle(observation: &serde_json::Value) -> fhir_types::codec::Value {
    let document = serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [
            { "fullUrl": "urn:uuid:0000-patient", "resource": {
                "resourceType": "Patient",
                "id": "ferrobridge-synthetic-patient-1",
                "identifier": [{
                    "system": "http://example.org/fhir/sid/ferrobridge-subject",
                    "value": "synthetic-subject-0001"
                }]
            } },
            { "fullUrl": "urn:uuid:0000-practitioner", "resource": {
                "resourceType": "Practitioner",
                "id": "ferrobridge-synthetic-practitioner-1",
                "name": [{ "family": "Synthetic" }]
            } },
            { "fullUrl": "urn:uuid:0000-observation", "resource": observation }
        ]
    });
    fhir_types::codec::Value::from_serde_json(document)
}

/// Returns how many contributions the stub CDR received.
pub(crate) async fn contributions(cdr: &MockServer) -> usize {
    cdr.received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| {
            request.method.as_str() == "POST"
                && request.url.path() == format!("/ehr/{EHR_ID}/contribution")
        })
        .count()
}

#[tokio::test]
async fn skip_and_count_commits_the_mapped_entry_and_types_every_skip() -> Result<(), Box<dyn Error>>
{
    let (cdr, facade) = facade().await?;
    let provenance = message();
    let ingested = facade
        .ingest(facade.client().clone())
        .ingest_bundle(
            &bundle(&observation()),
            UnmappedEntries::SkipAndCount,
            &provenance,
        )
        .await
        .map_err(|refused| format!("the Bundle was refused: {refused:?}"))?;

    let skipped: Vec<(&str, &str, &SkipReason)> = ingested
        .skipped()
        .map(|skip| {
            (
                skip.full_url.as_str(),
                skip.resource_type.as_str(),
                &skip.reason,
            )
        })
        .collect();
    assert_eq!(
        vec![
            (
                "urn:uuid:0000-patient",
                "Patient",
                &SkipReason::NoProgramForType
            ),
            (
                "urn:uuid:0000-practitioner",
                "Practitioner",
                &SkipReason::NoProgramForType
            ),
        ],
        skipped
    );
    let committed: Vec<(&str, &str)> = ingested
        .committed()
        .map(|entry| (entry.full_url.as_str(), entry.resource_type.as_str()))
        .collect();
    assert_eq!(
        vec![("urn:uuid:0000-observation", "Observation")],
        committed
    );
    assert_eq!(3, ingested.entries().len(), "one outcome per entry");
    assert!(matches!(
        ingested.entries().last(),
        Some(EntryOutcome::Committed(_))
    ));
    assert_eq!(
        Some(CONTRIBUTION),
        ingested.contribution().map(ContributionUid::as_str)
    );
    assert_eq!(EHR_ID, ingested.ehr_id().as_str());
    assert_eq!(1, contributions(&cdr).await, "the one mapped entry commits");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_message_origin_names_the_control_id_in_the_feeder_audit() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = facade().await?;
    let provenance = message();
    facade
        .ingest(facade.client().clone())
        .ingest_bundle(
            &bundle(&observation()),
            UnmappedEntries::SkipAndCount,
            &provenance,
        )
        .await
        .map_err(|refused| format!("the Bundle was refused: {refused:?}"))?;
    let received = cdr.received_requests().await.unwrap_or_default();
    let sent: serde_json::Value = received
        .iter()
        .find(|request| request.url.path() == format!("/ehr/{EHR_ID}/contribution"))
        .map(|request| serde_json::from_slice(&request.body))
        .ok_or("the Bundle sent a contribution")??;
    let versions = sent["versions"]
        .as_array()
        .ok_or("the contribution carries versions")?;
    assert_eq!(1, versions.len(), "one version per committed entry: {sent}");
    let item = &versions[0]["data"]["feeder_audit"]["originating_system_item_ids"][0];
    assert_eq!(
        Some(CONTROL_ID),
        item["id"].as_str(),
        "the message control id travels as the originating item: {item}"
    );
    assert_eq!(Some("ORU^R01"), item["type"].as_str());
    Ok(())
}

#[tokio::test]
async fn refuse_names_every_unmapped_entry_and_commits_nothing() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = facade().await?;
    let refused = facade
        .ingest(facade.client().clone())
        .ingest_bundle(
            &bundle(&observation()),
            UnmappedEntries::Refuse,
            &Provenance::EachResource,
        )
        .await
        .err()
        .ok_or("a Bundle with unmapped entries is refused under Refuse")?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, refused.status());
    let codes: Vec<IssueType> = refused
        .issues()
        .iter()
        .map(ferrobridge_server::facade::outcome::Issue::code)
        .collect();
    assert_eq!(
        vec![IssueType::NotSupported, IssueType::NotSupported],
        codes
    );
    let rendered: Vec<String> = refused
        .issues()
        .iter()
        .map(|issue| format!("{:?}", issue.build().location))
        .collect();
    assert!(
        rendered
            .first()
            .is_some_and(|text| text.contains("urn:uuid:0000-patient")),
        "{rendered:?}"
    );
    assert!(
        rendered
            .get(1)
            .is_some_and(|text| text.contains("urn:uuid:0000-practitioner")),
        "{rendered:?}"
    );
    assert_eq!(
        0,
        contributions(&cdr).await,
        "a refused Bundle commits nothing"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn skip_and_count_types_a_profile_no_program_claims() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = facade().await?;
    // The suite's mapping gives a measured value no place, so the entry states none.
    let mut claimed = observation();
    claimed
        .as_object_mut()
        .ok_or("the Observation is an object")?
        .remove("valueQuantity");
    let mut unclaimed = observation();
    unclaimed["meta"] = serde_json::json!({ "profile": ["http://example.org/other"] });
    let document = serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [
            { "fullUrl": "urn:uuid:0000-observation", "resource": claimed },
            { "fullUrl": "urn:uuid:0000-unclaimed", "resource": unclaimed }
        ]
    });
    let ingested = facade
        .ingest(facade.client().clone())
        .ingest_bundle(
            &fhir_types::codec::Value::from_serde_json(document),
            UnmappedEntries::SkipAndCount,
            &Provenance::EachResource,
        )
        .await
        .map_err(|refused| format!("the Bundle was refused: {refused:?}"))?;
    let reasons: Vec<&SkipReason> = ingested.skipped().map(|skip| &skip.reason).collect();
    assert_eq!(
        vec![&SkipReason::NoProgramForProfiles {
            profiles: vec![String::from("http://example.org/other")]
        }],
        reasons
    );
    assert_eq!(1, ingested.committed().count());
    assert_eq!(1, contributions(&cdr).await);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_bundle_whose_every_entry_is_skipped_commits_nothing_and_is_refused()
-> Result<(), Box<dyn Error>> {
    let (cdr, facade) = facade().await?;
    let document = serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [
            { "fullUrl": "urn:uuid:0000-practitioner", "resource": {
                "resourceType": "Practitioner",
                "name": [{ "family": "Synthetic" }]
            } }
        ]
    });
    let refused = facade
        .ingest(facade.client().clone())
        .ingest_bundle(
            &fhir_types::codec::Value::from_serde_json(document),
            UnmappedEntries::SkipAndCount,
            &Provenance::EachResource,
        )
        .await
        .err()
        .ok_or("a Bundle with nothing to commit is refused")?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, refused.status());
    assert_eq!(
        vec![IssueType::Required, IssueType::NotSupported],
        refused
            .issues()
            .iter()
            .map(ferrobridge_server::facade::outcome::Issue::code)
            .collect::<Vec<_>>(),
        "the refusal names the Bundle and then every skipped entry"
    );
    let skipped = refused.issues().get(1).ok_or("the skipped entry's issue")?;
    assert_eq!(
        vec![String::from("urn:uuid:0000-practitioner")],
        skipped.locations()
    );
    assert_eq!(
        Some("no loaded mapping answers for Practitioner"),
        skipped.diagnostics()
    );
    assert_eq!(0, contributions(&cdr).await);
    Ok(())
}

#[tokio::test]
async fn a_redelivered_message_is_recognised_by_its_control_id_and_commits_once()
-> Result<(), Box<dyn Error>> {
    let (cdr, facade) = facade().await?;
    let ingest = facade.ingest(facade.client().clone());
    let first = ingest
        .ingest_bundle(
            &bundle(&observation()),
            UnmappedEntries::SkipAndCount,
            &message(),
        )
        .await
        .map_err(|refused| format!("the first delivery was refused: {refused:?}"))?;
    // The redelivered message rebuilds its Bundle with a fresh resource id,
    // so only the control id can recognise it.
    let mut rebuilt = observation();
    rebuilt["id"] = serde_json::json!("ferrobridge-synthetic-observation-rebuilt");
    let second = ingest
        .ingest_bundle(&bundle(&rebuilt), UnmappedEntries::SkipAndCount, &message())
        .await
        .map_err(|refused| format!("the redelivery was refused: {refused:?}"))?;

    assert_eq!(
        &Commit::Contribution(ContributionUid::new(CONTRIBUTION)?),
        first.commit()
    );
    assert_eq!(&Commit::AlreadyConsumed, second.commit());
    assert_eq!(
        1,
        contributions(&cdr).await,
        "the redelivery commits nothing"
    );
    let placed = |ingested: &Ingested| {
        ingested
            .committed()
            .map(|entry| (entry.id.to_string(), entry.version.value().to_owned()))
            .collect::<Vec<_>>()
    };
    assert_eq!(placed(&first), placed(&second));
    assert_eq!(
        vec![(placed(&first)[0].0.clone(), String::from(VERSION))],
        placed(&second)
    );
    assert_eq!(2, second.skipped().count(), "the skips are typed again");
    Ok(())
}

#[tokio::test]
async fn a_number_used_again_for_another_message_commits_nothing() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = facade().await?;
    let ingest = facade.ingest(facade.client().clone());
    let bundle = bundle(&observation());
    ingest
        .ingest_bundle(&bundle, UnmappedEntries::SkipAndCount, &message())
        .await
        .map_err(|refused| format!("the first message was refused: {refused:?}"))?;
    let other = numbered(CONTROL_ID, &[2]);
    let refused = ingest
        .ingest_bundle(&bundle, UnmappedEntries::SkipAndCount, &other)
        .await
        .err()
        .ok_or("the second message is refused")?;
    assert!(refused.number_reused(), "{refused:?}");
    assert_eq!(1, contributions(&cdr).await);
    Ok(())
}

#[tokio::test]
async fn a_message_with_another_control_id_commits_again() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = facade().await?;
    let ingest = facade.ingest(facade.client().clone());
    ingest
        .ingest_bundle(
            &bundle(&observation()),
            UnmappedEntries::SkipAndCount,
            &message(),
        )
        .await
        .map_err(|refused| format!("the first message was refused: {refused:?}"))?;
    let other = numbered("MSG-0002", &[1]);
    let second = ingest
        .ingest_bundle(
            &bundle(&observation()),
            UnmappedEntries::SkipAndCount,
            &other,
        )
        .await
        .map_err(|refused| format!("the second message was refused: {refused:?}"))?;
    assert!(matches!(second.commit(), Commit::Contribution(_)));
    assert_eq!(2, contributions(&cdr).await);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_entries_of_one_message_bind_by_content_whatever_the_version_order()
-> Result<(), Box<dyn Error>> {
    // Every entry of one message names the same item in its FEEDER_AUDIT, so
    // a reversed version list is told apart by what each composition carries.
    let (cdr, facade) = facade_answering(Echo::Reversed).await?;
    let early = observation();
    let mut late = observation();
    late["id"] = serde_json::json!("ferrobridge-synthetic-observation-2");
    late["effectiveDateTime"] = serde_json::json!("2026-09-13T10:00:00+02:00");
    let document = serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [
            { "fullUrl": "urn:uuid:0000-early", "resource": early },
            { "fullUrl": "urn:uuid:0000-late", "resource": late }
        ]
    });
    let ingested = facade
        .ingest(facade.client().clone())
        .ingest_bundle(
            &fhir_types::codec::Value::from_serde_json(document),
            UnmappedEntries::Refuse,
            &message(),
        )
        .await
        .map_err(|refused| format!("the Bundle was refused: {refused:?}"))?;
    let bound: Vec<(String, String)> = ingested
        .committed()
        .map(|entry| {
            (
                entry.full_url.clone(),
                entry.version.versioned_object_id().value().to_owned(),
            )
        })
        .collect();
    let expected: Vec<(String, String)> = ["urn:uuid:0000-early", "urn:uuid:0000-late"]
        .iter()
        .zip(CONTAINERS)
        .map(|(full_url, container)| ((*full_url).to_owned(), (*container).to_owned()))
        .collect();
    assert_eq!(expected, bound);
    assert_eq!(1, contributions(&cdr).await);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_entries_of_one_message_bind_on_retry_from_the_contribution_read_back()
-> Result<(), Box<dyn Error>> {
    // The retry maps each entry again at a later instant, so the content that
    // tells the two entries apart is compared with the clock-filled times
    // masked.
    let (cdr, facade) = facade_answering(Echo::Minimal).await?;
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/contribution/{CONTRIBUTION}"
        )))
        .respond_with(ferrobridge_testkit::stubs::its_rest::not_found(
            "the contribution is not readable yet",
        ))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&cdr)
        .await;
    let early = observation();
    let mut late = observation();
    late["id"] = serde_json::json!("ferrobridge-synthetic-observation-2");
    late["effectiveDateTime"] = serde_json::json!("2026-09-13T10:00:00+02:00");
    let document = fhir_types::codec::Value::from_serde_json(serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [
            { "fullUrl": "urn:uuid:0000-early", "resource": early },
            { "fullUrl": "urn:uuid:0000-late", "resource": late }
        ]
    }));
    let ingest = facade.ingest(facade.client().clone());

    let refused = ingest
        .ingest_bundle(&document, UnmappedEntries::Refuse, &message())
        .await
        .err()
        .ok_or("the first binding fails while the contribution cannot be read back")?;
    assert_eq!(StatusCode::INTERNAL_SERVER_ERROR, refused.status());

    let retried = ingest
        .ingest_bundle(&document, UnmappedEntries::Refuse, &message())
        .await
        .map_err(|refused| format!("the retry was refused: {refused:?}"))?;
    assert_eq!(&Commit::AlreadyConsumed, retried.commit());
    let bound: Vec<(String, String)> = retried
        .committed()
        .map(|entry| {
            (
                entry.full_url.clone(),
                entry.version.versioned_object_id().value().to_owned(),
            )
        })
        .collect();
    let expected: Vec<(String, String)> = ["urn:uuid:0000-early", "urn:uuid:0000-late"]
        .iter()
        .zip(CONTAINERS)
        .map(|(full_url, container)| ((*full_url).to_owned(), (*container).to_owned()))
        .collect();
    assert_eq!(expected, bound);
    assert_eq!(1, contributions(&cdr).await, "the retry commits nothing");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_entry_the_program_refuses_is_counted_as_a_mapping_failure() -> Result<(), Box<dyn Error>>
{
    let (cdr, facade) = facade().await?;
    let usage = Arc::new(ferrobridge_server::usage_report::window());
    let facade = facade.with_usage(Arc::clone(&usage));
    let mut refused_by_the_engine = observation();
    refused_by_the_engine["code"] = serde_json::json!({ "coding": [{ "system": "http://example.org/fhir/CodeSystem/synthetic" }] });
    let refused = facade
        .ingest(facade.client().clone())
        .ingest_bundle(
            &bundle(&refused_by_the_engine),
            UnmappedEntries::SkipAndCount,
            &message(),
        )
        .await
        .err()
        .ok_or("an entry the program refuses refuses the Bundle")?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, refused.status());
    assert_eq!(
        vec![IssueType::Processing],
        refused
            .issues()
            .iter()
            .map(ferrobridge_server::facade::outcome::Issue::code)
            .collect::<Vec<_>>(),
        "the engine refused the entry: {refused:?}"
    );
    assert_eq!(0, contributions(&cdr).await, "nothing is committed");
    assert_eq!(
        1,
        crate::support::counter(&usage.take(), "mapping_failures"),
        "{refused:?}"
    );
    let committed = facade
        .ingest(facade.client().clone())
        .ingest_bundle(
            &bundle(&observation()),
            UnmappedEntries::SkipAndCount,
            &message(),
        )
        .await;
    assert!(committed.is_ok(), "{committed:?}");
    assert_eq!(
        0,
        crate::support::counter(&usage.take(), "mapping_failures"),
        "a mapped entry is no failure"
    );
    Ok(())
}

/// Every lane that commits a message or a transaction goes through this one
/// path, so the number of the patient it names is kept here for all of them.
#[tokio::test]
async fn a_message_keeps_the_number_of_the_patient_it_names() -> Result<(), Box<dyn Error>> {
    use secrecy::ExposeSecret as _;

    let (_cdr, facade) = facade().await?;
    facade
        .ingest(facade.client().clone())
        .ingest_bundle(
            &bundle(&observation()),
            UnmappedEntries::SkipAndCount,
            &message(),
        )
        .await
        .map_err(|refused| format!("the Bundle was refused: {refused:?}"))?;
    let kept = facade.store().numbers_of(CONTAINER).await?;
    let values: Vec<&str> = kept
        .iter()
        .map(|number| number.value().expose_secret())
        .collect();
    assert_eq!(vec!["synthetic-subject-0001"], values);
    Ok(())
}
