// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an operator sees of the warnings the identity source answers beside a feed it took.
//!
//! No specification governs it: our own design. Every name, date and number is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::collections::BTreeSet;
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use ferrobridge_operator_api::inbound::{
    NoticeCount, NoticeKind, NoticedPatient, PatientsToLookAt,
};
use ferrobridge_operator_api::sources::{Kind, Write};
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::inbound::bodies::Body;
use ferrobridge_server::inbound::event::{Change, DedupeKey, Event};
use ferrobridge_server::inbound::store::{InboxStore, Returned};
use ferrobridge_server::inbound::worker::Handler as _;
use ferrobridge_server::sources::Source;
use ferrobridge_testkit::containers;
use serde_json::json;
use wiremock::{Mock, ResponseTemplate, matchers};

use super::apply::{FEED_PATH, Holding, LOCAL, TENANT, Upstreams};
use super::store::{create, sources, webhook};
use crate::support::{Logs, PIX_PATH, mount_holder, subscriber};

/// The number the events are about.
const NUMBER: &str = "local-0001";

/// Two sources that register the patient [`NUMBER`], over one inbox, and their upstreams.
struct Case {
    upstreams: Upstreams,
    inbox: InboxStore,
    queue: Queue,
    /// A webhook source, which is read, and an MLLP source, whose event carries the patient.
    sources: [Source; 2],
    _kept: (containers::Postgres, tempfile::TempDir),
}

impl Case {
    /// Opens one, `None` unless `FERROBRIDGE_E2E=1`.
    async fn open() -> Result<Option<Self>, Box<dyn Error>> {
        let Some((postgres, store)) = crate::store::sealed_store().await? else {
            return Ok(None);
        };
        let secrets = tempfile::tempdir()?;
        let held = sources(&store, secrets.path())?;
        let mllp = Write {
            name: String::from("northhosp-adt"),
            kind: Kind::Mllp,
            enabled: true,
            document: json!({"routes": [{
                "sending_application": "ADMIT", "source_cidrs": ["127.0.0.0/8"]
            }], "patient_domains": [LOCAL]}),
        };
        Ok(Some(Self {
            upstreams: Upstreams::start().await,
            inbox: InboxStore::new(store.pool().clone()).with_seal(store.seal().cloned()),
            queue: Queue::new(store.pool().clone()),
            sources: [
                create(&held, &webhook("ons", &[TENANT], 4)).await?,
                create(&held, &mllp).await?,
            ],
            _kept: (postgres, secrets),
        }))
    }

    /// Answers every feed from now on with a success and an issue of severity `warning` for
    /// each of `issues`, its type and the place in the Patient it names.
    async fn warns(&self, issues: &[(&str, &str)], priority: u8) {
        let issues: Vec<_> = issues
            .iter()
            .map(|(code, place)| {
                json!({
                    "severity": "warning", "code": code, "expression": [place],
                    "diagnostics": "a text that could quote SYN-OTHER-1"
                })
            })
            .collect();
        let outcome = json!({"resourceType": "OperationOutcome", "issue": issues});
        Mock::given(matchers::method("PUT"))
            .and(matchers::path(FEED_PATH))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_raw(outcome.to_string(), "application/fhir+json"),
            )
            .with_priority(priority)
            .mount(&self.upstreams.cdr)
            .await;
    }

    /// Applies the `number`th event of `source` about the patient `entity`, and gives its item
    /// back as done.
    #[expect(
        clippy::disallowed_methods,
        reason = "a fixture id is non-key randomness, a random version 4 UUID"
    )]
    async fn registers(
        &self,
        source: &Source,
        (entity, number): (&str, u8),
    ) -> Result<(), Box<dyn Error>> {
        let is_mllp = source.name != "ons";
        let tenant = if is_mllp { LOCAL } else { TENANT };
        let event = Event {
            change: Change::Upsert,
            tenant: Some(tenant.to_owned()),
            entity: entity.to_owned(),
            dedupe_key: DedupeKey::of(vec![json!(entity), json!(number)]),
            stamp: None,
        };
        if is_mllp {
            let patient = json!({
                "resourceType": "Patient",
                "identifier": [
                    {"system": LOCAL, "value": entity},
                    {"system": "http://example.org/fhir/sid/other", "value": "SYN-OTHER-1"}
                ],
                "name": [{"family": "Synthetic", "given": ["Sam"]}],
                "birthDate": "1980-01-01"
            });
            let body = Body::new(patient.to_string().into_bytes());
            self.inbox
                .accept_with_body(source.id, tenant, &event, &body)
                .await?;
        } else {
            self.inbox.accept(source.id, tenant, &event).await?;
        }
        let worker = uuid::Uuid::new_v4();
        let claimed = self
            .inbox
            .claim(worker, Duration::from_secs(60), 1)
            .await?
            .items;
        let item = claimed.into_iter().next().ok_or("one item waits")?;
        let handler = self
            .upstreams
            .handler(Arc::new(Holding))
            .with_inbox(Some(self.inbox.clone()));
        let applied = handler.apply(source, &item).await;
        applied.map_err(|failed| failed.reason)?;
        self.inbox.give_back(&item, worker, Returned::Done).await?;
        Ok(())
    }
}

/// The number of `kind` that `source` has to look at.
fn count(listed: &PatientsToLookAt, source: &str, kind: NoticeKind) -> u64 {
    let of = |one: &&NoticeCount| one.source == source && one.kind == kind;
    listed.counts.iter().find(of).map_or(0, |one| one.patients)
}

/// The kinds a patient is listed for who can be another person.
const ANOTHER: [NoticeKind; 3] = [
    NoticeKind::GivenName,
    NoticeKind::BirthDate,
    NoticeKind::Patient,
];

#[tokio::test]
async fn a_warning_of_the_index_is_kept_with_the_patient_and_the_ehr_is_ensured()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::open().await? else {
        return Ok(());
    };
    let number = ("code-invalid", "Patient.identifier[1]");
    case.warns(&[number], 4).await;
    let logs = Logs::default();
    let captured = tracing::subscriber::set_default(subscriber(
        ferrohealth_telemetry::section::Rendering::Json,
        "info",
        false,
        logs.clone(),
    ));
    for source in &case.sources {
        case.registers(source, (NUMBER, 1)).await?;
    }
    drop(captured);
    assert_eq!(2, case.upstreams.count("PUT", FEED_PATH).await);
    assert_eq!(
        1,
        case.upstreams.count("POST", "/ehr").await,
        "the patient has one EHR"
    );
    let listed = case.inbox.to_look_at(&[NoticeKind::Number]).await?;
    let sources: BTreeSet<_> = listed
        .patients
        .iter()
        .map(|one| one.source.as_str())
        .collect();
    assert_eq!(BTreeSet::from(["northhosp-adt", "ons"]), sources);
    for one in &listed.patients {
        assert_eq!(NUMBER, one.entity);
        assert_eq!([NoticeKind::Number], *one.kinds);
        assert_eq!(1, count(&listed, &one.source, NoticeKind::Number));
    }
    assert!(
        case.inbox.to_look_at(&ANOTHER).await?.patients.is_empty(),
        "a number that is not kept is no other person"
    );
    let text = logs.text();
    let said = text
        .lines()
        .filter(|line| line.contains("took a patient and warned"));
    assert_eq!(2, said.count(), "{text}");
    assert!(
        !text.contains("SYN-OTHER-1") && !text.contains(NUMBER),
        "{text}"
    );
    let failed = case
        .queue
        .page(&Filter {
            limit: 50,
            ..Filter::default()
        })
        .await?;
    assert!(failed.failures.is_empty(), "nothing failed");

    // The index keeps the number now.
    case.warns(&[], 1).await;
    for source in &case.sources {
        case.registers(source, (NUMBER, 2)).await?;
    }
    let listed = case.inbox.to_look_at(&[NoticeKind::Number]).await?;
    assert_eq!(PatientsToLookAt::default(), listed);
    Ok(())
}

#[tokio::test]
async fn a_changed_name_or_birth_date_stays_listed_after_an_event_that_changes_nothing()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::open().await? else {
        return Ok(());
    };
    let [ons, adt] = &case.sources;
    mount_holder(&case.upstreams.cdr, ("Bo", "1980-01-01"), 9).await;
    // FerroPIX 0.0.76 warns of the same change, at a place that names no identifier.
    case.warns(&[("business-rule", "Patient.name")], 4).await;
    for source in &case.sources {
        case.registers(source, (NUMBER, 1)).await?;
    }
    mount_holder(&case.upstreams.cdr, ("Sam", "1951-07-23"), 8).await;
    case.warns(&[], 3).await;
    case.registers(ons, ("local-0002", 1)).await?;
    mount_holder(&case.upstreams.cdr, ("Sam", "1980-01-01"), 7).await;
    for source in &case.sources {
        case.registers(source, (NUMBER, 2)).await?;
    }
    let listed = case.inbox.to_look_at(&ANOTHER).await?;
    let of = |source: &Source, entity: &str| {
        let is_it = |one: &&NoticedPatient| one.source == source.name && one.entity == entity;
        listed
            .patients
            .iter()
            .find(is_it)
            .map(|one| one.kinds.clone())
    };
    let both = Some(vec![NoticeKind::GivenName, NoticeKind::Patient]);
    assert_eq!(both, of(ons, NUMBER), "one line for the patient");
    assert_eq!(both, of(adt, NUMBER));
    assert_eq!(Some(vec![NoticeKind::BirthDate]), of(ons, "local-0002"));
    assert_eq!(3, listed.patients.len());
    assert_eq!("local-0002", listed.patients[0].entity, "the newest first");
    assert_eq!(1, count(&listed, "ons", NoticeKind::GivenName));
    Ok(())
}

#[tokio::test]
async fn a_warning_about_the_patients_own_number_can_mean_another_person()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::open().await? else {
        return Ok(());
    };
    // FerroPIX says there that another patient had the number, and that a new one was begun.
    case.warns(&[("business-rule", "Patient.identifier[0]")], 4)
        .await;
    for source in &case.sources {
        case.registers(source, (NUMBER, 1)).await?;
    }
    let listed = case.inbox.to_look_at(&ANOTHER).await?;
    let kinds: Vec<_> = listed
        .patients
        .iter()
        .map(|one| one.kinds.as_slice())
        .collect();
    assert_eq!([[NoticeKind::Patient]; 2], *kinds);
    Ok(())
}

#[tokio::test]
async fn a_change_stays_listed_when_the_first_attempt_fails_after_the_feed()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::open().await? else {
        return Ok(());
    };
    let ons = &case.sources[0];
    mount_holder(&case.upstreams.cdr, ("Bo", "1980-01-01"), 9).await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .respond_with(ResponseTemplate::new(503))
        .with_priority(1)
        .mount(&case.upstreams.cdr)
        .await;
    assert!(case.registers(ons, (NUMBER, 1)).await.is_err());
    assert_eq!(1, case.upstreams.count("PUT", FEED_PATH).await);
    let listed = case.inbox.to_look_at(&ANOTHER).await?;
    assert_eq!(1, listed.patients.len(), "{listed:?}");
    Ok(())
}

#[tokio::test]
async fn what_is_listed_of_a_patient_goes_with_their_item() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::open().await? else {
        return Ok(());
    };
    case.warns(&[("business-rule", "Patient.identifier[1]")], 4)
        .await;
    case.registers(&case.sources[0], (NUMBER, 1)).await?;
    let listed = case.inbox.to_look_at(&[NoticeKind::Number]).await?;
    assert_eq!(1, listed.patients.len());
    sqlx::query("DELETE FROM inbound_work WHERE entity_key = $1")
        .bind(NUMBER)
        .execute(case.inbox.pool())
        .await?;
    let listed = case.inbox.to_look_at(&[NoticeKind::Number]).await?;
    assert_eq!(PatientsToLookAt::default(), listed);
    Ok(())
}
