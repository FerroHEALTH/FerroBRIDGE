// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The outbound FHIR lane: each changed composition reaches a `wiremock`
//! FHIR endpoint as one R4 `transaction` Bundle
//! (<https://hl7.org/fhir/R4/http.html#transaction>), each resource `PUT` by
//! its id with `meta.versionId` and `meta.source`; a deletion and an erasure
//! `DELETE` what the composition was delivered as; a resource without a
//! subject is refused as poisoned; and a refused delivery leaves the event
//! unfinished. The delivery record lives in the state store, so the cases run
//! only when `FERROBRIDGE_E2E=1` admits the harness.

use std::error::Error;

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::change_feed::ChangedVersion;
use ferrobridge_server::change_feed::Domain;
use ferrobridge_server::change_feed::Event;
use ferrobridge_server::change_feed::Ledger;
use ferrobridge_server::change_feed::Position;
use ferrobridge_server::change_feed::Seq;
use ferrobridge_server::change_feed::follow::Consumer;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::outbound::Outbound;
use ferrobridge_server::outbound::Settings;
use ferrobridge_server::outbound::sink::Sink;
use ferrobridge_server::retry::Failure;
use ferrobridge_server::store::lease::Term;
use ferrobridge_testkit::containers;
use ferrohealth_secret::secret_url::SecretUrl;
use ferrohealth_smart::client::outbound::OutboundClient;
use ferrohealth_smart::config::ServerTls;
use ferrohealth_smart::config::endpoint::EndpointSection;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::CONTAINER;
use super::EHR_ID;
use super::Harness;
use super::VERSION_ONE;
use super::VERSION_TWO;
use super::create_one;
use super::harness;
use super::stub::COMPLETE;
use super::stub::INCOMPLETE;
use super::stub::mount_deleted;
use super::stub::mount_read;
use super::stub::mount_version_read;
use super::stub::mount_versions;

/// One case: the facade, the lane and the endpoint.
pub(super) struct Lane {
    /// The facade over the stub CDR.
    pub(super) harness: Harness,
    /// The FHIR endpoint.
    pub(super) endpoint: MockServer,
    /// The lane.
    pub(super) outbound: Outbound,
    /// The lease the lane's follower holds, which its commits are fenced by.
    pub(super) term: Term,
    /// The state store's container, kept for the case.
    _postgres: containers::Postgres,
}

impl Lane {
    /// Commits what the lane staged, as its follower does at the end of a
    /// pass.
    pub(super) async fn commit(&self) -> Result<(), Box<dyn Error>> {
        let mut ledger = Ledger::new(&self.term);
        self.outbound.commit(&mut ledger).await?;
        ledger.commit().await?;
        Ok(())
    }

    /// Returns the references the record holds for [`CONTAINER`].
    pub(super) async fn recorded(&self) -> Result<Vec<String>, Box<dyn Error>> {
        let refs: Option<Vec<String>> = sqlx::query_scalar(
            "SELECT refs FROM outbound_delivered WHERE versioned_object_id = $1",
        )
        .bind(CONTAINER)
        .fetch_optional(self.term.pool())
        .await?;
        Ok(refs.unwrap_or_default())
    }
}

/// Returns a lane over `harness` delivering to an endpoint that answers
/// `status`, `None` unless `FERROBRIDGE_E2E=1` admits the harness.
pub(super) async fn lane(harness: Harness, status: u16) -> Result<Option<Lane>, Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(None);
    }
    let (endpoint, outbound, term, postgres) =
        delivering(std::sync::Arc::clone(&harness.facade), status).await?;
    Ok(Some(Lane {
        harness,
        endpoint,
        outbound,
        term,
        _postgres: postgres,
    }))
}

/// Returns an endpoint that answers `status`, the lane that delivers to it what `facade` reads,
/// the lease that lane commits under, and its state store.
pub(crate) async fn delivering(
    facade: std::sync::Arc<Facade>,
    status: u16,
) -> Result<(MockServer, Outbound, Term, containers::Postgres), Box<dyn Error>> {
    let postgres = containers::postgres().await?;
    let (store, term) = crate::change_feed::led(postgres.url()).await?;
    let endpoint = MockServer::start().await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/fhir"))
        .respond_with(ResponseTemplate::new(status))
        .mount(&endpoint)
        .await;
    let settings = Settings {
        reader: ferrobridge_server::change_feed::ReaderName::new("fhir-outbound")?,
        sink: Sink::new(OutboundClient::build(
            &EndpointSection {
                url: SecretUrl::new(format!("{}/fhir", endpoint.uri())),
                timeout: ferrohealth_config::units::Duration::from_secs(5),
                ..EndpointSection::default()
            },
            "fhir_outbound.endpoint",
            &ServerTls,
        )?),
    };
    let client = facade.client().clone();
    let outbound = Outbound::start(&settings, facade, client, &store);
    Ok((endpoint, outbound, term, postgres))
}

/// Returns the event that changed [`CONTAINER`] in [`EHR_ID`], an erasure
/// when `erasure` is set.
pub(super) fn event(seq: u64, change_type: &str, erasure: bool) -> Result<Event, Box<dyn Error>> {
    let of = (EHR_ID, CONTAINER);
    Ok(Event {
        erasure,
        ..changed(seq, change_type, of)?
    })
}

/// Returns the event that changed the composition `container` in `ehr_id`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn changed(
    seq: u64,
    change_type: &str,
    (ehr_id, container): (&str, &str),
) -> Result<Event, Box<dyn Error>> {
    Ok(Event {
        position: Position::Outbox {
            domain: Domain::Clinical,
            seq: Seq::new(seq),
        },
        erasure: false,
        contribution_id: None,
        ehr_id: Some(EhrId::new(ehr_id)?),
        committed_at: None,
        versions: vec![ChangedVersion {
            vo_id: Some(container.parse()?),
            kind: String::from("COMPOSITION"),
            sys_version: None,
            version_tree_id: None,
            change_type: change_type.to_owned(),
            template_id: None,
        }],
        envelope: serde_json::Map::new(),
    })
}

/// Returns the Bundles the endpoint received.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) async fn bundles(endpoint: &MockServer) -> Vec<serde_json::Value> {
    endpoint
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter_map(|request| serde_json::from_slice(&request.body).ok())
        .collect()
}

/// Returns the Bundle the lane sends for `stored`, the composition the CDR of
/// `harness` holds at [`VERSION_ONE`], `None` unless `FERROBRIDGE_E2E=1` admits
/// the harness.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn sent(
    harness: Harness,
    stored: &serde_json::Value,
) -> Result<Option<serde_json::Value>, Box<dyn Error>> {
    mount_read(&harness.cdr, VERSION_ONE, stored).await;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(None);
    };
    lane.outbound.process(&event(1, "249", false)?).await?;
    let [bundle] = <[_; 1]>::try_from(bundles(&lane.endpoint).await)
        .map_err(|several| format!("{} Bundles, not one", several.len()))?;
    Ok(Some(bundle))
}

/// Returns the resources of the type `kind` that `bundle` puts.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn put<'a>(bundle: &'a serde_json::Value, kind: &str) -> Vec<&'a serde_json::Value> {
    bundle["entry"].as_array().map_or_default(|entries| {
        entries
            .iter()
            .filter(|entry| entry["request"]["method"] == "PUT")
            .map(|entry| &entry["resource"])
            .filter(|resource| resource["resourceType"] == kind)
            .collect()
    })
}

/// Returns the `request.method` and `request.url` of every entry of
/// `bundle`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn requests(bundle: &serde_json::Value) -> Vec<(String, String)> {
    bundle["entry"].as_array().map_or_default(|entries| {
        entries
            .iter()
            .map(|entry| {
                (
                    entry["request"]["method"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    entry["request"]["url"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                )
            })
            .collect()
    })
}

#[tokio::test]
async fn a_changed_composition_is_put_with_its_id_version_and_source() -> Result<(), Box<dyn Error>>
{
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(());
    };
    lane.outbound.process(&event(1, "249", false)?).await?;
    let received = bundles(&lane.endpoint).await;
    assert_eq!(1, received.len(), "one event, one Bundle");
    let bundle = &received[0];
    assert_eq!(Some("transaction"), bundle["type"].as_str(), "{bundle}");
    assert_eq!(
        vec![(String::from("PUT"), format!("Condition/{id}"))],
        requests(bundle),
        "{bundle}"
    );
    let resource = &bundle["entry"][0]["resource"];
    assert_eq!(Some(id.as_str()), resource["id"].as_str(), "{resource}");
    assert_eq!(
        Some("1"),
        resource["meta"]["versionId"].as_str(),
        "{resource}"
    );
    assert!(
        resource["meta"]["source"]
            .as_str()
            .is_some_and(|source| source.contains(EHR_ID)),
        "meta.source names the composition the resource came from: {resource}"
    );
    assert!(!resource["subject"].is_null(), "{resource}");
    Ok(())
}

#[tokio::test]
async fn an_event_sends_no_entry_about_somebody_else() -> Result<(), Box<dyn Error>> {
    // openEHR RM 1.1.0 EHR IM, ENTRY.subject: of the patient's diagnosis and
    // the mother's beside it, the endpoint takes the patient's alone (#3209).
    let harness = harness().await;
    let id = create_one(&harness).await?;
    let mut stored = harness.composition();
    let entries = stored["content"]
        .as_array_mut()
        .ok_or("the composition has content")?;
    let mut mothers = entries.first().cloned().ok_or("it has an entry")?;
    crate::support::about_mother(&mut mothers);
    entries.push(mothers);
    mount_read(&harness.cdr, VERSION_ONE, &stored).await;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(());
    };
    lane.outbound.process(&event(1, "249", false)?).await?;
    let received = bundles(&lane.endpoint).await;
    assert_eq!(1, received.len(), "one event, one Bundle");
    assert_eq!(
        vec![(String::from("PUT"), format!("Condition/{id}"))],
        requests(&received[0]),
        "{}",
        received[0]
    );
    Ok(())
}

#[tokio::test]
async fn an_event_delivered_again_puts_the_same_resource() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(());
    };
    lane.outbound.process(&event(1, "249", false)?).await?;
    lane.outbound.process(&event(1, "249", false)?).await?;
    let received = bundles(&lane.endpoint).await;
    assert_eq!(2, received.len());
    assert_eq!(
        requests(&received[0]),
        requests(&received[1]),
        "a delivery sent twice is the same upsert, at least once"
    );
    Ok(())
}

#[tokio::test]
async fn an_older_version_that_arrives_last_puts_the_version_that_stands()
-> Result<(), Box<dyn Error>> {
    // No specification governs the feed: our own design. The lane reads the latest version
    // whatever the event names, so the order the events arrive in changes nothing.
    let harness = harness().await;
    create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(());
    };
    for (seq, version) in [(7, 2), (8, 1)] {
        let mut arrived = event(seq, "251", false)?;
        for changed in &mut arrived.versions {
            changed.sys_version = Some(version);
        }
        lane.outbound.process(&arrived).await?;
    }
    let received = bundles(&lane.endpoint).await;
    assert_eq!(2, received.len());
    assert_eq!(received[0], received[1], "the same version both times");
    lane.commit().await?;
    let held = lane.outbound.held(None).await?;
    let held: Vec<(&str, String, bool)> = held
        .compositions
        .iter()
        .map(|one| {
            (
                one.ehr_id.as_str(),
                one.composition.to_string(),
                one.outlives_deletion,
            )
        })
        .collect();
    assert_eq!(vec![(EHR_ID, CONTAINER.to_owned(), false)], held);
    assert_eq!(
        0,
        lane.outbound
            .held(Some(CONTAINER))
            .await?
            .compositions
            .len()
    );
    Ok(())
}

#[tokio::test]
async fn a_deleted_composition_is_retracted() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(());
    };
    lane.outbound.process(&event(1, "249", false)?).await?;
    lane.commit().await?;
    assert_eq!(vec![format!("Condition/{id}")], lane.recorded().await?);
    lane.harness.cdr.reset().await;
    mount_deleted(&lane.harness.cdr, VERSION_TWO).await;
    lane.outbound.process(&event(2, "523", false)?).await?;
    lane.commit().await?;
    let received = bundles(&lane.endpoint).await;
    assert_eq!(
        vec![(String::from("DELETE"), format!("Condition/{id}"))],
        requests(&received[1]),
        "the deletion retracts what the composition was delivered as"
    );
    assert!(lane.recorded().await?.is_empty(), "the record forgets it");
    Ok(())
}

#[tokio::test]
async fn an_event_of_a_draft_waits_for_the_version_its_author_finishes()
-> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    let composition = harness.composition();
    super::drafts::mount_draft(&harness, VERSION_ONE, INCOMPLETE, &composition).await;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(());
    };
    lane.outbound.process(&event(1, "249", false)?).await?;
    lane.commit().await?;
    assert!(
        bundles(&lane.endpoint).await.is_empty(),
        "nothing is sent of a draft"
    );
    assert_eq!(Vec::<String>::new(), lane.recorded().await?);
    lane.harness.cdr.reset().await;
    mount_read(&lane.harness.cdr, VERSION_TWO, &composition).await;
    lane.outbound.process(&event(2, "251", false)?).await?;
    lane.commit().await?;
    let received = bundles(&lane.endpoint).await;
    assert_eq!(1, received.len(), "{received:?}");
    assert_eq!(
        vec![(String::from("PUT"), format!("Condition/{id}"))],
        requests(&received[0]),
        "the finished version is sent"
    );
    Ok(())
}

#[tokio::test]
async fn a_draft_over_a_sent_version_retracts_nothing() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    let composition = harness.composition();
    super::drafts::mount_draft(&harness, VERSION_TWO, INCOMPLETE, &composition).await;
    mount_version_read(&harness.cdr, VERSION_ONE, &composition).await;
    mount_versions(
        &harness.cdr,
        &[(VERSION_ONE, COMPLETE), (VERSION_TWO, INCOMPLETE)],
    )
    .await;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(());
    };
    // Both versions were committed before the lane read the first event.
    for seq in [1, 2] {
        lane.outbound.process(&event(seq, "249", false)?).await?;
        lane.commit().await?;
    }
    assert_eq!(vec![format!("Condition/{id}")], lane.recorded().await?);
    for bundle in bundles(&lane.endpoint).await {
        assert_eq!(
            vec![(String::from("PUT"), format!("Condition/{id}"))],
            requests(&bundle)
        );
        assert_eq!(
            Some("1"),
            bundle["entry"][0]["resource"]["meta"]["versionId"].as_str(),
            "{bundle}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_version_marked_inactive_is_retracted_and_goes_out_again_once_complete()
-> Result<(), Box<dyn Error>> {
    // openEHR RM development Common, §Abandoned and Inactive States; what a receiver is told of
    // it is our own design (#3867).
    let harness = harness().await;
    let id = create_one(&harness).await?;
    let composition = harness.composition();
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(());
    };
    lane.outbound.process(&event(1, "249", false)?).await?;
    lane.commit().await?;
    lane.harness.cdr.reset().await;
    super::drafts::mount_draft(
        &lane.harness,
        VERSION_TWO,
        super::drafts::INACTIVE,
        &composition,
    )
    .await;
    mount_version_read(&lane.harness.cdr, VERSION_ONE, &composition).await;
    mount_versions(
        &lane.harness.cdr,
        &[
            (VERSION_ONE, COMPLETE),
            (VERSION_TWO, super::drafts::INACTIVE),
        ],
    )
    .await;
    lane.outbound.process(&event(2, "251", false)?).await?;
    lane.commit().await?;
    assert!(lane.recorded().await?.is_empty(), "the record forgets it");
    lane.harness.cdr.reset().await;
    mount_read(
        &lane.harness.cdr,
        &VERSION_TWO.replace("::2", "::3"),
        &composition,
    )
    .await;
    lane.outbound.process(&event(3, "251", false)?).await?;
    lane.commit().await?;
    let received = bundles(&lane.endpoint).await;
    let sent: Vec<_> = received.iter().map(requests).collect();
    let of = |method: &str| vec![(method.to_owned(), format!("Condition/{id}"))];
    assert_eq!(vec![of("PUT"), of("DELETE"), of("PUT")], sent);
    Ok(())
}

/// The upgrade page says to store a document as complete and then as inactive again when an earlier
/// release sent its inactive version as a current one.
#[tokio::test]
async fn a_version_stored_as_complete_and_as_inactive_again_is_retracted()
-> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    let composition = harness.composition();
    // What the earlier release did with the second version.
    mount_read(&harness.cdr, VERSION_TWO, &composition).await;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(());
    };
    lane.outbound.process(&event(1, "251", false)?).await?;
    lane.commit().await?;
    assert!(!lane.recorded().await?.is_empty(), "the receiver holds it");
    lane.harness.cdr.reset().await;
    let third = VERSION_TWO.replace("::2", "::3");
    let fourth = VERSION_TWO.replace("::2", "::4");
    mount_read(&lane.harness.cdr, &third, &composition).await;
    lane.outbound.process(&event(2, "251", false)?).await?;
    lane.commit().await?;
    lane.harness.cdr.reset().await;
    let inactive = super::drafts::INACTIVE;
    super::drafts::mount_draft(&lane.harness, &fourth, inactive, &composition).await;
    mount_versions(
        &lane.harness.cdr,
        &[
            (VERSION_ONE, COMPLETE),
            (VERSION_TWO, inactive),
            (&third, COMPLETE),
            (&fourth, inactive),
        ],
    )
    .await;
    lane.outbound.process(&event(3, "251", false)?).await?;
    lane.commit().await?;
    assert!(lane.recorded().await?.is_empty(), "the record forgets it");
    let received = bundles(&lane.endpoint).await;
    let sent: Vec<_> = received.iter().map(requests).collect();
    let retracted = vec![("DELETE".to_owned(), format!("Condition/{id}"))];
    assert_eq!(Some(&retracted), sent.last(), "{sent:?}");
    Ok(())
}

#[tokio::test]
async fn an_erased_composition_is_retracted() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(());
    };
    lane.outbound.process(&event(1, "249", false)?).await?;
    lane.commit().await?;
    lane.outbound.process(&event(2, "erase", true)?).await?;
    lane.commit().await?;
    assert!(lane.recorded().await?.is_empty(), "the record forgets it");
    let received = bundles(&lane.endpoint).await;
    assert_eq!(
        vec![(String::from("DELETE"), format!("Condition/{id}"))],
        requests(&received[1]),
        "the erasure retracts what the composition was delivered as"
    );
    Ok(())
}

#[tokio::test]
async fn an_erased_ehr_retracts_every_composition_the_record_holds() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(());
    };
    lane.outbound.process(&event(1, "249", false)?).await?;
    lane.commit().await?;
    let mut erased = event(2, "erase", true)?;
    erased.versions = vec![ChangedVersion {
        vo_id: None,
        kind: String::from("EHR"),
        sys_version: None,
        version_tree_id: None,
        change_type: String::from("erase"),
        template_id: None,
    }];
    lane.outbound.process(&erased).await?;
    lane.commit().await?;
    let received = bundles(&lane.endpoint).await;
    assert_eq!(
        vec![(String::from("DELETE"), format!("Condition/{id}"))],
        requests(&received[1]),
        "the EHR's erasure retracts each composition the record holds for it"
    );
    assert_eq!(
        Vec::<String>::new(),
        lane.recorded().await?,
        "the record forgets it"
    );
    Ok(())
}

#[tokio::test]
async fn a_resource_without_a_subject_is_refused_and_never_sent() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(());
    };
    let error = lane
        .outbound
        .process(&event(1, "249", false)?)
        .await
        .expect_err("a resource no identity binds to a subject is refused");
    assert_eq!(Failure::Poisoned, error.failure(), "{error}");
    let cause = error.source().map(ToString::to_string);
    assert!(
        cause
            .as_deref()
            .is_some_and(|cause| cause.ends_with("names no subject, so it is not emitted")),
        "the refusal names the missing subject: {cause:?}"
    );
    assert!(
        bundles(&lane.endpoint).await.is_empty(),
        "nothing reaches the endpoint"
    );
    Ok(())
}

#[tokio::test]
async fn an_unavailable_endpoint_leaves_the_event_transient() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let Some(lane) = lane(harness, 503).await? else {
        return Ok(());
    };
    let error = lane
        .outbound
        .process(&event(1, "249", false)?)
        .await
        .expect_err("a 503 does not finish the event");
    assert_eq!(Failure::Transient, error.failure(), "{error}");
    Ok(())
}

#[tokio::test]
async fn a_refused_delivery_is_poisoned() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let Some(lane) = lane(harness, 422).await? else {
        return Ok(());
    };
    let error = lane
        .outbound
        .process(&event(1, "249", false)?)
        .await
        .expect_err("a 422 refuses the content");
    assert_eq!(Failure::Poisoned, error.failure(), "{error}");
    Ok(())
}

/// Returns `error` and every cause below it, joined as a parked event's
/// cause line joins them.
pub(super) fn chain(error: &dyn Error) -> String {
    let mut line = error.to_string();
    let mut cause = error.source();
    while let Some(source) = cause {
        line.push_str(": ");
        line.push_str(&source.to_string());
        cause = source.source();
    }
    line
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_refused_delivery_keeps_the_codes_and_places_of_the_endpoints_outcome()
-> Result<(), Box<dyn Error>> {
    let endpoint = MockServer::start().await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/fhir"))
        .respond_with(
            ResponseTemplate::new(422)
                .insert_header("Content-Type", "application/fhir+json")
                .set_body_json(serde_json::json!({
                    "resourceType": "OperationOutcome",
                    "issue": [
                        {
                            "severity": "error",
                            "code": "invalid",
                            "diagnostics": "synthetic-diagnostic-value",
                            "expression": ["Bundle.entry[0].resource.subject"]
                        },
                        {
                            "severity": "error",
                            "code": "value",
                            "details": {"text": "synthetic-detail-value"},
                            "expression": ["Observation.code.coding.where(code = 'synthetic-code')"]
                        }
                    ]
                })),
        )
        .mount(&endpoint)
        .await;
    let sink = Sink::new(OutboundClient::build(
        &EndpointSection {
            url: SecretUrl::new(format!("{}/fhir", endpoint.uri())),
            timeout: ferrohealth_config::units::Duration::from_secs(5),
            ..EndpointSection::default()
        },
        "fhir_outbound.endpoint",
        &ServerTls,
    )?);
    let error = sink
        .deliver(br#"{"resourceType":"Bundle","type":"transaction"}"#)
        .await
        .expect_err("a 422 refuses the content");
    assert!(!error.is_transient(), "{error}");
    let cause = chain(&error);
    assert_eq!(
        "the FHIR endpoint refused the delivery with 422 Unprocessable Entity: \
         the OperationOutcome lists error invalid at Bundle.entry[0].resource.subject; \
         error value at an expression withheld",
        cause
    );
    assert!(
        !cause.contains("synthetic-"),
        "no text of the outcome: {cause}"
    );
    Ok(())
}

#[tokio::test]
async fn a_copy_the_endpoint_will_not_delete_never_holds_back_what_was_corrected()
-> Result<(), Box<dyn Error>> {
    // R4 http.html#delete: a server may refuse a delete for referential integrity (409), and a
    // transaction with one then fails whole.
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(());
    };
    let (stands, copy) = (format!("Condition/{id}"), "Condition/second-copy");
    sqlx::query(
        "INSERT INTO outbound_delivered (versioned_object_id, ehr_id, refs) VALUES ($1, $2, $3)",
    )
    .bind(CONTAINER)
    .bind(EHR_ID)
    .bind(vec![stands.clone(), copy.to_owned()])
    .execute(lane.term.pool())
    .await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/fhir"))
        .and(matchers::body_string_contains(copy))
        .respond_with(ResponseTemplate::new(409))
        .with_priority(1)
        .mount(&lane.endpoint)
        .await;

    let error = lane
        .outbound
        .process(&event(1, "249", false)?)
        .await
        .expect_err("a copy that stays is told");
    assert_eq!(Failure::Poisoned, error.failure(), "{error}");
    let told = chain(&error);
    assert!(told.contains(copy), "it names the copy that stays: {told}");
    assert!(!told.contains(&stands), "and no other: {told}");
    let put = (String::from("PUT"), stands.clone());
    let delete = (String::from("DELETE"), copy.to_owned());
    let sent: Vec<_> = bundles(&lane.endpoint).await.iter().map(requests).collect();
    assert_eq!(
        vec![
            vec![put.clone(), delete.clone()],
            vec![put.clone()],
            vec![delete.clone()]
        ],
        sent
    );
    lane.commit().await?;
    assert_eq!(
        vec![stands.clone(), copy.to_owned()],
        lane.recorded().await?
    );

    // Once nothing points at the copy, the event tried again takes it away.
    lane.endpoint.reset().await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/fhir"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&lane.endpoint)
        .await;
    lane.outbound.process(&event(1, "249", false)?).await?;
    let sent: Vec<_> = bundles(&lane.endpoint).await.iter().map(requests).collect();
    assert_eq!(vec![vec![put, delete]], sent);
    lane.commit().await?;
    assert_eq!(vec![stands], lane.recorded().await?);
    Ok(())
}

#[tokio::test]
async fn a_deleted_report_takes_away_every_result_the_endpoint_lets_go()
-> Result<(), Box<dyn Error>> {
    // R4 http.html#delete, as above: the event deletes alone, one result is referred to by
    // something else there, and a medication by the order that goes in the same event.
    let harness = harness().await;
    create_one(&harness).await?;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(());
    };
    let (medication, order) = ("Medication/m", "MedicationRequest/r");
    let (referred, other) = ("Observation/referred", "Observation/other");
    sqlx::query(
        "INSERT INTO outbound_delivered (versioned_object_id, ehr_id, refs) VALUES ($1, $2, $3)",
    )
    .bind(CONTAINER)
    .bind(EHR_ID)
    .bind(
        [medication, order, other, referred]
            .map(str::to_owned)
            .to_vec(),
    )
    .execute(lane.term.pool())
    .await?;
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{CONTAINER}"
        )))
        .respond_with(ResponseTemplate::new(204))
        .with_priority(1)
        .mount(&lane.harness.cdr)
        .await;
    super::stub::version_mock(
        "version",
        (VERSION_ONE, "523", super::stub::COMMITTED),
        None,
    )
    .with_priority(1)
    .mount(&lane.harness.cdr)
    .await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/fhir"))
        .and(matchers::body_string_contains(referred))
        .respond_with(ResponseTemplate::new(409))
        .with_priority(1)
        .mount(&lane.endpoint)
        .await;
    // The medication is refused once, while its order still stands.
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/fhir"))
        .and(matchers::body_string_contains(medication))
        .respond_with(ResponseTemplate::new(409))
        .up_to_n_times(1)
        .with_priority(2)
        .mount(&lane.endpoint)
        .await;

    let error = lane
        .outbound
        .process(&event(2, "523", false)?)
        .await
        .expect_err("a result that stays is told");
    assert_eq!(Failure::Poisoned, error.failure(), "{error}");
    let told = chain(&error);
    assert!(told.contains(referred), "it names what stays: {told}");
    for gone in [medication, order, other] {
        assert!(!told.contains(gone), "and not {gone}: {told}");
    }
    let sent: Vec<Vec<String>> = bundles(&lane.endpoint)
        .await
        .iter()
        .map(|bundle| requests(bundle).into_iter().map(|(_, url)| url).collect())
        .collect();
    assert_eq!(
        vec![
            vec![medication, order, other, referred],
            vec![medication],
            vec![order],
            vec![other],
            vec![referred],
            vec![medication],
            vec![referred],
            vec![referred],
        ],
        sent
    );
    lane.commit().await?;
    assert_eq!(vec![referred.to_owned()], lane.recorded().await?);
    Ok(())
}
