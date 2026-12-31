// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The one inbound handler: an upsert resolves, minimises and feeds the
//! patient over ITI-104, asks ITI-83 for its pseudonym and ensures exactly
//! one EHR; a source's merge is forwarded as Resolve Duplicate; a remove changes
//! nothing at the identity source or in the CDR.

use std::collections::BTreeSet;
use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::cdr::ids::{EhrId, SubjectId, SubjectNamespace};
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::{MemoryStore, Store};
use ferrobridge_server::inbound::apply::{Apply, Resolve, Resolved, Step};
use ferrobridge_server::inbound::event::Change;
use ferrobridge_server::inbound::store::{Claimed, WorkKey};
use ferrobridge_server::inbound::worker::{Came, Handler};
use ferrobridge_server::sources::Source;
use ferrobridge_server::sources::document::Tenant;
use ferrobridge_testkit::containers;
use ferrobridge_testkit::stubs::its_rest;
use fhir_types::codec::Value;
use openehr_its::rest::generated::ehr::client::EhrGetBySubjectOutcome;
use wiremock::{Mock, MockServer, Respond, ResponseTemplate, matchers};

use crate::facade::{EHR_ID, client};
use crate::support::{
    PIX_PATH, identity_source_accepting, mount_no_search, mount_nobody, pseudonym_answer,
};

/// The domain the stub identity source answers pseudonyms in.
const DOMAIN: &str = "urn:oid:2.999.9";

/// The pseudonym the stub identity source answers.
const PSEUDONYM: &str = "synthetic-pseudonym-7";

/// The tenant of the source and its local identifier system.
pub(crate) const TENANT: &str = "t1";

/// The local identifier system of [`TENANT`].
pub(crate) const LOCAL: &str = "urn:example:t1";

/// The path the identity source's `Patient` type is fed at (ITI-104).
pub(crate) const FEED_PATH: &str = "/pix/Patient";

/// A source holding one synthetic patient with more than the feed carries.
#[derive(Debug, Default)]
pub(crate) struct Holding;

impl Resolve for Holding {
    fn patient<'a>(&'a self, _: &'a Source, _: &'a Tenant, entity: &'a str) -> Step<'a, Resolved> {
        Box::pin(std::future::ready(Ok(Resolved::Patient(held(entity)))))
    }
}

/// A source that holds its patient no more.
#[derive(Debug, Default)]
pub(crate) struct Gone;

impl Resolve for Gone {
    fn patient<'a>(&'a self, _: &'a Source, _: &'a Tenant, _: &'a str) -> Step<'a, Resolved> {
        Box::pin(std::future::ready(Ok(Resolved::Removed)))
    }
}

/// A source that merged its patient into `local-0002`, stating it with a
/// `replaced-by` link.
#[derive(Debug, Default)]
struct Merged;

impl Resolve for Merged {
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn patient<'a>(&'a self, _: &'a Source, _: &'a Tenant, entity: &'a str) -> Step<'a, Resolved> {
        let mut patient = serde_json::to_value(held(entity)).expect("a JSON Patient");
        patient["link"] = serde_json::json!([{
            "other": {"identifier": {"system": LOCAL, "value": "local-0002"}},
            "type": "replaced-by"
        }]);
        Box::pin(std::future::ready(Ok(Resolved::Patient(
            serde_json::from_value::<Value>(patient).expect("a legal Patient"),
        ))))
    }
}

/// Returns the synthetic patient the source holds for `entity`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn held(entity: &str) -> Value {
    let patient = serde_json::json!({
        "resourceType": "Patient",
        "id": "source-side-id",
        "identifier": [{"system": "http://example.org/fhir/sid/other", "value": "SYN-OTHER-1"}],
        "name": [{"family": "Synthetic", "given": ["Sam"]}],
        "birthDate": "1980-01-01",
        "gender": "unknown",
        "telecom": [{"system": "phone", "value": "+31000000000"}],
        "address": [{"city": "Nowhere"}],
        "text": {"status": "generated", "div": format!("<div>{entity}</div>")}
    });
    serde_json::from_value::<Value>(patient).expect("a legal Patient")
}

/// Mounts on `server` an identity source that takes every ITI-104 update
/// with `status` and knows nobody by a number (ITI-78).
pub(crate) async fn mount_feed(server: &MockServer, status: u16) {
    mount_nobody(server).await;
    Mock::given(matchers::method("PUT"))
        .and(matchers::path(FEED_PATH))
        .respond_with(ResponseTemplate::new(status))
        .mount(server)
        .await;
}

/// The webhook source serving [`TENANT`].
pub(crate) fn source() -> Source {
    Source::fixed(&crate::inbound::store::webhook("ons", &[TENANT], 1)).expect("a legal source")
}

/// The item of `entity` asking for `change`.
pub(crate) fn item(entity: &str, change: Change) -> Claimed {
    Claimed {
        key: WorkKey {
            source_id: source().id,
            tenant: TENANT.to_owned(),
            entity: entity.to_owned(),
        },
        generation: 1,
        change,
        attempts: 0,
        event: None,
        kept_for: None,
        holder: uuid::Uuid::from_u128(7),
        lease: super::store::LEASE,
    }
}

/// The upstreams and the identity map one case runs against.
pub(crate) struct Upstreams {
    pub(crate) cdr: MockServer,
    store: Arc<MemoryStore>,
}

impl Upstreams {
    /// Starts a CDR holding no EHR for the subject, creating [`EHR_ID`] on
    /// the first `POST /ehr`, and an identity source taking every feed and
    /// answering [`PSEUDONYM`].
    pub(crate) async fn start() -> Self {
        Self::feeding(201).await
    }

    /// Starts the upstreams of [`Self::start`] with an identity source that
    /// answers every feed with `status`.
    async fn feeding(status: u16) -> Self {
        let cdr = MockServer::start().await;
        mount_feed(&cdr, status).await;
        Mock::given(matchers::method("POST"))
            .and(matchers::path(PIX_PATH))
            .respond_with(pseudonym_answer(DOMAIN, PSEUDONYM))
            .mount(&cdr)
            .await;
        Mock::given(matchers::method("GET"))
            .and(matchers::path("/ehr"))
            .respond_with(its_rest::not_found("no EHR for the subject"))
            .mount(&cdr)
            .await;
        Mock::given(matchers::method("POST"))
            .and(matchers::path("/ehr"))
            .respond_with(ResponseTemplate::new(201).insert_header("ETag", format!("\"{EHR_ID}\"")))
            .mount(&cdr)
            .await;
        Self {
            cdr,
            store: Arc::new(MemoryStore::default()),
        }
    }

    /// Starts the upstreams of [`Self::start`] with `index` answering every feed.
    pub(crate) async fn indexed(index: impl Respond + 'static) -> Self {
        let started = Self::start().await;
        Mock::given(matchers::method("PUT"))
            .and(matchers::path(FEED_PATH))
            .respond_with(index)
            .with_priority(2)
            .mount(&started.cdr)
            .await;
        started
    }

    /// Returns the handler over `resolve`.
    pub(crate) fn handler(&self, resolve: Arc<dyn Resolve>) -> Apply {
        self.handler_over(resolve, true)
    }

    /// Returns the handler over `resolve` and an identity source that offers a patient search when
    /// `offers` says so.
    pub(crate) fn handler_over(&self, resolve: Arc<dyn Resolve>, offers: bool) -> Apply {
        let identity =
            identity_source_accepting(&format!("{}/pix", self.cdr.uri()), DOMAIN, &[LOCAL]);
        let identity = Arc::unwrap_or_clone(identity).offering_patient_search(offers);
        let identity = Arc::new(identity);
        let store: Arc<dyn Store> = crate::facade::handle(&self.store);
        Apply::new(resolve, identity, client(&self.cdr), store)
    }

    /// Returns the bodies of the ITI-104 updates the identity source took,
    /// with the condition each named.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    pub(crate) async fn fed(&self) -> Result<Vec<(String, serde_json::Value)>, Box<dyn Error>> {
        self.cdr
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .filter(|request| request.method.as_str() == "PUT" && request.url.path() == FEED_PATH)
            .map(|request| {
                Ok((
                    request.url.query().unwrap_or_default().to_owned(),
                    serde_json::from_slice(&request.body)?,
                ))
            })
            .collect()
    }

    /// Returns how many requests of `method` reached `path`.
    pub(crate) async fn count(&self, method: &str, path: &str) -> usize {
        self.cdr
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .filter(|request| request.method.as_str() == method && request.url.path() == path)
            .count()
    }
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_upsert_feeds_the_minimised_patient_and_ensures_its_one_ehr()
-> Result<(), Box<dyn Error>> {
    let upstreams = Upstreams::start().await;
    let handler = upstreams.handler(Arc::new(Holding));
    handler
        .apply(&source(), &item("local-0001", Change::Upsert))
        .await
        .map_err(|failed| failed.reason)?;
    let fed = upstreams.fed().await?;
    let (condition, patient) = fed.first().ok_or("one patient was fed")?;
    assert_eq!(
        format!(
            "identifier={}",
            url::form_urlencoded::byte_serialize(format!("{LOCAL}|local-0001").as_bytes())
                .collect::<String>()
        ),
        *condition,
        "PIXm 3.1.0 §2:3.104.4.1: the update is conditional on the local identifier"
    );
    assert_eq!(
        serde_json::json!({
            "resourceType": "Patient",
            "identifier": [
                {"system": LOCAL, "value": "local-0001"},
                {"system": "http://example.org/fhir/sid/other", "value": "SYN-OTHER-1"}
            ],
            "name": [{"family": "Synthetic", "given": ["Sam"]}],
            "birthDate": "1980-01-01",
            "gender": "unknown"
        }),
        *patient,
        "only the minimised elements and the local identifier are fed"
    );
    let asked = upstreams
        .cdr
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .find(|request| request.url.path() == PIX_PATH)
        .ok_or("the identity source was asked")?;
    let asked = String::from_utf8(asked.body)?;
    assert!(
        asked.contains(LOCAL) && asked.contains("local-0001") && asked.contains(DOMAIN),
        "ITI-83 asks by the local identifier for the pseudonym domain: {asked}"
    );
    assert_eq!(
        1,
        upstreams.count("POST", "/ehr").await,
        "one EHR is created"
    );
    let person = PersonId::new(DOMAIN, PSEUDONYM)?;
    assert_eq!(
        Some(EhrId::new(EHR_ID)?),
        upstreams.store.ehr_of(&person).await?,
        "the identity map binds the pseudonym to the EHR"
    );
    Ok(())
}

/// A source holding two girls of one birth with one placeholder name, in the
/// order their identifiers end on.
#[derive(Debug, Default)]
struct Twins;

impl Resolve for Twins {
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn patient<'a>(&'a self, _: &'a Source, _: &'a Tenant, entity: &'a str) -> Step<'a, Resolved> {
        let mut patient = serde_json::to_value(held(entity)).expect("a JSON Patient");
        patient["name"] =
            serde_json::json!([{"use": "temp", "family": "Synthetic", "given": ["Baby girl"]}]);
        patient["gender"] = "female".into();
        patient["multipleBirthInteger"] = u8::from(entity.ends_with('2')).saturating_add(1).into();
        Box::pin(std::future::ready(Ok(Resolved::Patient(
            serde_json::from_value::<Value>(patient).expect("a legal Patient"),
        ))))
    }
}

#[tokio::test]
async fn two_newborns_of_one_placeholder_name_are_told_apart_by_their_order()
-> Result<(), Box<dyn Error>> {
    let upstreams = Upstreams::start().await;
    let handler = upstreams.handler(Arc::new(Twins));
    for entity in ["local-0001", "local-0002"] {
        handler
            .apply(&source(), &item(entity, Change::Upsert))
            .await
            .map_err(|failed| failed.reason)?;
    }
    let fed = upstreams.fed().await?;
    let [(_, first), (_, second)] = fed.as_slice() else {
        return Err(format!("{} patients were fed", fed.len()).into());
    };
    for same in ["name", "birthDate", "gender"] {
        assert_eq!(first[same], second[same], "{same} does not tell them apart");
    }
    assert_eq!("temp", first["name"][0]["use"]);
    assert_eq!(Some(1), first["multipleBirthInteger"].as_u64());
    assert_eq!(Some(2), second["multipleBirthInteger"].as_u64());
    Ok(())
}

#[tokio::test]
async fn a_second_upsert_of_the_patient_creates_no_second_ehr() -> Result<(), Box<dyn Error>> {
    let upstreams = Upstreams::start().await;
    let handler = upstreams.handler(Arc::new(Holding));
    for _ in 0..2 {
        handler
            .apply(&source(), &item("local-0001", Change::Upsert))
            .await
            .map_err(|failed| failed.reason)?;
    }
    assert_eq!(1, upstreams.count("POST", "/ehr").await);
    Ok(())
}

#[tokio::test]
async fn the_survivor_of_a_merge_gets_a_record_beside_the_merged_one() -> Result<(), Box<dyn Error>>
{
    let upstreams = Upstreams::start().await;
    let merged = "synthetic-pseudonym-before";
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .respond_with(crate::support::merged_answer(DOMAIN, (PSEUDONYM, merged)))
        .with_priority(1)
        .mount(&upstreams.cdr)
        .await;
    let before = PersonId::new(DOMAIN, merged)?;
    let older = EhrId::new("bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f22")?;
    upstreams.store.record_ehr(&before, &older).await?;
    upstreams
        .handler(Arc::new(Holding))
        .apply(&source(), &item("local-0001", Change::Upsert))
        .await
        .map_err(|failed| failed.reason)?;
    assert_eq!(1, upstreams.count("POST", "/ehr").await);
    let survivor = upstreams
        .store
        .ehr_of(&PersonId::new(DOMAIN, PSEUDONYM)?)
        .await?;
    assert_eq!(Some(EhrId::new(EHR_ID)?), survivor);
    Ok(())
}

#[tokio::test]
async fn two_workers_ensuring_one_patient_at_once_end_with_one_ehr() -> Result<(), Box<dyn Error>> {
    let cdr = MockServer::start().await;
    mount_feed(&cdr, 200).await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .respond_with(pseudonym_answer(DOMAIN, PSEUDONYM))
        .mount(&cdr)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .respond_with(its_rest::not_found("no EHR for the subject"))
        .up_to_n_times(2)
        .with_priority(1)
        .mount(&cdr)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .respond_with(ResponseTemplate::new(200).set_body_string(crate::facade::ehr_body()))
        .with_priority(2)
        .mount(&cdr)
        .await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/ehr"))
        .respond_with(ResponseTemplate::new(201).insert_header("ETag", format!("\"{EHR_ID}\"")))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&cdr)
        .await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/ehr"))
        .respond_with(ResponseTemplate::new(409))
        .with_priority(2)
        .mount(&cdr)
        .await;
    let upstreams = Upstreams {
        cdr,
        store: Arc::new(MemoryStore::default()),
    };
    let first = upstreams.handler(Arc::new(Holding));
    let second = upstreams.handler(Arc::new(Holding));
    let (source, item) = (source(), item("local-0001", Change::Upsert));
    let (one, two) = tokio::join!(first.apply(&source, &item), second.apply(&source, &item));
    one.map_err(|failed| failed.reason)?;
    two.map_err(|failed| failed.reason)?;
    let person = PersonId::new(DOMAIN, PSEUDONYM)?;
    assert_eq!(
        Some(EhrId::new(EHR_ID)?),
        upstreams.store.ehr_of(&person).await?
    );
    Ok(())
}

/// `PIXm` 3.1.0 §2:3.104.4.1.1, §2:3.104.4.3.3: a removal is no revision, and a Remove Patient would
/// hide the number from a later query, so neither is sent.
#[tokio::test]
async fn a_removal_at_the_source_sends_nothing() -> Result<(), Box<dyn Error>> {
    let told: Arc<dyn Resolve> = Arc::new(Holding);
    let found: Arc<dyn Resolve> = Arc::new(Gone);
    for (resolve, change) in [(told, Change::Remove), (found, Change::Upsert)] {
        let upstreams = Upstreams::start().await;
        let handler = upstreams.handler(resolve);
        let came = handler.apply(&source(), &item("local-0001", change)).await;
        assert_eq!(Ok(Came::Removed), came);
        let asked = upstreams.cdr.received_requests().await.unwrap_or_default();
        assert_eq!(
            0,
            asked.len(),
            "neither the identity source nor the CDR is told"
        );
    }
    Ok(())
}

/// A patient with one number, and one with two: what comes in later under either number finds the
/// EHR the patient has, and a new feed states the name and the birth date again.
#[tokio::test]
async fn what_comes_after_a_removal_finds_the_same_ehr() -> Result<(), Box<dyn Error>> {
    for later in ["local-0001", "local-0002"] {
        let upstreams = Upstreams::start().await;
        let handler = upstreams.handler(Arc::new(Holding));
        for number in BTreeSet::from(["local-0001", later]) {
            let first = handler
                .apply(&source(), &item(number, Change::Upsert))
                .await;
            first.map_err(|failed| failed.reason)?;
        }
        let person = PersonId::new(DOMAIN, PSEUDONYM)?;
        let stood = upstreams.store.ehr_of(&person).await?;
        assert!(stood.is_some(), "the patient has an EHR");
        let fed = upstreams.fed().await?.len();
        let removed = handler
            .apply(&source(), &item("local-0001", Change::Remove))
            .await;
        assert_eq!(Ok(Came::Removed), removed);
        assert_eq!(fed, upstreams.fed().await?.len(), "nothing is fed");

        let again = handler.apply(&source(), &item(later, Change::Upsert)).await;
        again.map_err(|failed| failed.reason)?;
        assert_eq!(stood, upstreams.store.ehr_of(&person).await?, "{later}");
        assert_eq!(1, upstreams.count("POST", "/ehr").await, "{later}: one EHR");
        let feeds = upstreams.fed().await?;
        assert_eq!(fed + 1, feeds.len(), "{later}");
        for (_, patient) in feeds {
            assert_eq!("Synthetic", patient["name"][0]["family"], "{patient}");
            assert_eq!("1980-01-01", patient["birthDate"], "{patient}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_source_that_declares_no_resolution_parks_its_items() -> Result<(), Box<dyn Error>> {
    let upstreams = Upstreams::start().await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://nobody:nothing@127.0.0.1:1/none?sslmode=disable")?;
    let sources = Arc::new(ferrobridge_server::sources::Sources::new(pool, None));
    let handler = upstreams.handler(Arc::new(
        ferrobridge_server::inbound::resolve::Declared::new(sources),
    ));
    let failed = handler
        .apply(&source(), &item("local-0001", Change::Upsert))
        .await
        .expect_err("an undeclared resolution fails for good");
    assert_eq!("resolution-undeclared", failed.reason);
    Ok(())
}

#[tokio::test]
async fn a_refused_feed_parks_before_any_pseudonym() -> Result<(), Box<dyn Error>> {
    // #2048: a 400, 403 or 422 parks the item; nothing reaches ITI-83 or the CDR.
    let upstreams = Upstreams::feeding(422).await;
    let handler = upstreams.handler(Arc::new(Holding));
    let failed = handler
        .apply(&source(), &item("local-0001", Change::Upsert))
        .await
        .expect_err("a refused feed fails");
    assert_eq!("feed-refused", failed.reason);
    assert_eq!(ferrobridge_server::retry::Failure::Poisoned, failed.failure);
    assert_eq!(0, upstreams.count("POST", PIX_PATH).await);
    assert_eq!(0, upstreams.count("POST", "/ehr").await);
    Ok(())
}

#[tokio::test]
async fn a_registration_waits_for_an_index_that_does_not_say_who_has_the_number()
-> Result<(), Box<dyn Error>> {
    // No specification governs this: our own design. Without an answer an update could replace
    // another patient, unless the configuration says that the index offers no patient search.
    let answers = [
        ((404, None), "holder-refused", None),
        ((405, None), "holder-refused", None),
        ((501, None), "holder-refused", None),
        ((401, None), "holder-refused", Some("holder-refused")),
        ((403, None), "holder-refused", Some("holder-refused")),
        (
            (503, None),
            "holder-unavailable",
            Some("holder-unavailable"),
        ),
    ];
    for (answer, closed, said) in answers {
        for (offers, expected) in [(true, Some(closed)), (false, said)] {
            let upstreams = Upstreams::start().await;
            mount_no_search(&upstreams.cdr, answer, 250).await;
            let handler = upstreams.handler_over(Arc::new(Holding), offers);
            let applied = handler
                .apply(&source(), &item("local-0001", Change::Upsert))
                .await;
            let failed = applied.err().map(|failed| failed.reason);
            assert_eq!(expected, failed.as_deref(), "{answer:?}, offers {offers}");
            let fed = upstreams.count("PUT", FEED_PATH).await;
            assert_eq!(usize::from(expected.is_none()), fed, "{answer:?}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn an_unavailable_identity_source_runs_the_feed_again() -> Result<(), Box<dyn Error>> {
    let upstreams = Upstreams::feeding(503).await;
    let handler = upstreams.handler(Arc::new(Holding));
    let failed = handler
        .apply(&source(), &item("local-0001", Change::Upsert))
        .await
        .expect_err("an unavailable identity source fails the attempt");
    assert_eq!("feed-unavailable", failed.reason);
    assert_eq!(
        ferrobridge_server::retry::Failure::Transient,
        failed.failure
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_source_merge_reaches_the_identity_source_as_resolve_duplicate()
-> Result<(), Box<dyn Error>> {
    // PIXm 3.1.0 §2:3.104.4.2.2: the subsumed patient, with a replaced-by link to
    // the survivor, updated on the subsumed identifier; the bridge decides nothing.
    let upstreams = Upstreams::start().await;
    let handler = upstreams.handler(Arc::new(Merged));
    handler
        .apply(&source(), &item("local-0001", Change::Upsert))
        .await
        .map_err(|failed| failed.reason)?;
    let fed = upstreams.fed().await?;
    assert_eq!(1, fed.len());
    let (condition, patient) = &fed[0];
    assert!(condition.contains("local-0001"), "{condition}");
    assert_eq!(
        serde_json::json!([{
            "other": {"identifier": {"system": LOCAL, "value": "local-0002"}},
            "type": "replaced-by"
        }]),
        patient["link"]
    );
    assert_eq!(0, upstreams.count("POST", PIX_PATH).await);
    assert_eq!(0, upstreams.count("POST", "/ehr").await);
    Ok(())
}

#[tokio::test]
async fn an_item_of_a_tenant_the_source_does_not_serve_parks() -> Result<(), Box<dyn Error>> {
    let upstreams = Upstreams::start().await;
    let handler = upstreams.handler(Arc::new(Holding));
    let mut unknown = item("local-0001", Change::Upsert);
    unknown.key.tenant = String::from("t9");
    let failed = handler
        .apply(&source(), &unknown)
        .await
        .expect_err("an unknown tenant fails for good");
    assert_eq!("tenant-unknown", failed.reason);
    Ok(())
}

/// The event type code and the subtype codes of one record.
type Kind = (String, Vec<String>);

/// Returns the event type code and the subtype codes of each record.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn kinds(records: &[serde_json::Value]) -> Vec<Kind> {
    records
        .iter()
        .map(|record| {
            let subtypes = record["subtype"].as_array().map_or_default(|subtypes| {
                subtypes
                    .iter()
                    .filter_map(|subtype| subtype["code"].as_str().map(str::to_owned))
                    .collect()
            });
            (
                record["type"]["code"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                subtypes,
            )
        })
        .collect()
}

#[tokio::test]
async fn each_feed_and_ehr_create_is_recorded_in_the_outbox() -> Result<(), Box<dyn Error>> {
    // #2048: the system's import record and the BALP ITI-104 Source record of the
    // feed, the ITI-83 Consumer record of the query and the record of the EHR create.
    // PDQm 3.2.0 §2:3.78.5.1 asks the Consumer for a record of each ITI-78 query as well: who
    // has the number is asked before each feed (#3811).
    let Some(state) = crate::audit::state().await? else {
        return Ok(());
    };
    let arr = crate::audit::repository().await;
    let upstreams = Upstreams::start().await;
    let log = crate::audit::access_log(&arr, &state.1, &upstreams.cdr.uri().parse()?, None).await?;
    let identity =
        identity_source_accepting(&format!("{}/pix", upstreams.cdr.uri()), DOMAIN, &[LOCAL]);
    let identity = Arc::new((*identity).clone().audited(Arc::clone(log.recorder())));
    let store: Arc<dyn Store> = crate::facade::handle(&upstreams.store);
    let handler = Apply::new(Arc::new(Holding), identity, client(&upstreams.cdr), store)
        .with_access_log(Some(log));
    handler
        .apply(&source(), &item("local-0001", Change::Upsert))
        .await
        .map_err(|failed| failed.reason)?;
    let first = kinds(&crate::audit::records(&arr, 5).await?);
    assert_eq!(5, first.len(), "{first:?}");
    let count = |found: &dyn Fn(&Kind) -> bool| first.iter().filter(|kind| found(kind)).count();
    let names = |kind: &Kind, code: &str| kind.1.iter().any(|subtype| subtype == code);
    assert_eq!(
        1,
        count(&|kind| kind.0 == "110107"),
        "the import: {first:?}"
    );
    assert_eq!(
        1,
        count(&|kind| names(kind, "ITI-104")),
        "the Source: {first:?}"
    );
    assert_eq!(
        1,
        count(&|kind| names(kind, "ITI-83")),
        "the Consumer: {first:?}"
    );
    assert_eq!(
        1,
        count(&|kind| names(kind, "ITI-78")),
        "the question who has the number: {first:?}"
    );
    assert_eq!(
        1,
        count(&|kind| kind.0 == "rest" && kind.1 == ["create"]),
        "the EHR create: {first:?}"
    );
    handler
        .apply(&source(), &item("local-0001", Change::Upsert))
        .await
        .map_err(|failed| failed.reason)?;
    let second = crate::audit::records(&arr, 9).await?;
    assert_eq!(
        9,
        second.len(),
        "an EHR found again is no create: {second:?}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a fixture id is non-key randomness, a random version 4 UUID"
)]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_hl7v2_merge_carried_in_its_event_reaches_the_identity_source_as_resolve_duplicate()
-> Result<(), Box<dyn Error>> {
    // PIXm 3.1.0 §2:3.104.4.2.2: an A40's MRG-1 replaced by its PID-3, read from the
    // sealed body of the event the item was claimed at.
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let secrets = tempfile::tempdir()?;
    let sources = crate::inbound::store::sources(&store, secrets.path())?;
    let mllp = crate::inbound::store::create(
        &sources,
        &ferrobridge_operator_api::sources::Write {
            name: String::from("northhosp-adt"),
            kind: ferrobridge_operator_api::sources::Kind::Mllp,
            enabled: true,
            document: serde_json::json!({"routes": [{
                "sending_application": "ADMIT", "sending_facility": "NORTHHOSP",
                "source_cidrs": ["127.0.0.0/8"]
            }], "patient_domains": [LOCAL]}),
        },
    )
    .await?;
    let inbox = ferrobridge_server::inbound::store::InboxStore::new(store.pool().clone())
        .with_seal(store.seal().cloned());
    let statement = serde_json::json!({
        "resourceType": "Patient",
        "identifier": [{"system": LOCAL, "value": "local-0001"}],
        "link": [{
            "other": {"identifier": {"system": LOCAL, "value": "local-0002"}},
            "type": "replaced-by"
        }]
    });
    inbox
        .accept_with_body(
            mllp.id,
            LOCAL,
            &ferrobridge_server::inbound::event::Event {
                change: Change::Upsert,
                tenant: Some(LOCAL.to_owned()),
                entity: String::from("local-0001"),
                dedupe_key: ferrobridge_server::inbound::event::DedupeKey::of(vec![
                    serde_json::json!("hl7v2"),
                    serde_json::json!("MSG-A40"),
                    serde_json::json!(0),
                ]),
                stamp: Some(String::from("2026-11-25T10:00:00Z")),
            },
            &ferrobridge_server::inbound::bodies::Body::new(statement.to_string().into_bytes()),
        )
        .await?;
    let claimed = inbox
        .claim(uuid::Uuid::new_v4(), std::time::Duration::from_secs(30), 1)
        .await?
        .items
        .remove(0);
    let upstreams = Upstreams::start().await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://nobody:nothing@127.0.0.1:1/none?sslmode=disable")?;
    let sources = Arc::new(ferrobridge_server::sources::Sources::new(pool, None));
    let handler = upstreams
        .handler(Arc::new(
            ferrobridge_server::inbound::resolve::Declared::new(sources),
        ))
        .with_inbox(Some(inbox));
    handler
        .apply(&mllp, &claimed)
        .await
        .map_err(|failed| failed.reason)?;
    let fed = upstreams.fed().await?;
    assert_eq!(1, fed.len());
    let (condition, patient) = &fed[0];
    assert!(condition.contains("local-0001"), "{condition}");
    assert_eq!(statement["link"], patient["link"]);
    assert_eq!(0, upstreams.count("POST", "/ehr").await);
    Ok(())
}

#[tokio::test]
async fn against_the_reference_cdr_an_upsert_ensures_one_ehr_under_the_pseudonym()
-> Result<(), Box<dyn Error>> {
    // ITS-REST 1.1.0 ehr.html: the EHR is created with EHR_STATUS.subject.external_ref
    // naming the pseudonym, and found again by that subject.
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let client = CdrClient::new(&CdrConfig::new(cdr.base_url().parse()?))?;
    let pix = MockServer::start().await;
    mount_feed(&pix, 201).await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .respond_with(pseudonym_answer(DOMAIN, PSEUDONYM))
        .mount(&pix)
        .await;
    let handler = |store: &Arc<MemoryStore>| {
        let identity = identity_source_accepting(&format!("{}/pix", pix.uri()), DOMAIN, &[LOCAL]);
        Apply::new(
            Arc::new(Holding),
            identity,
            client.clone(),
            crate::facade::handle(store),
        )
    };
    let first = Arc::new(MemoryStore::default());
    handler(&first)
        .apply(&source(), &item("local-0001", Change::Upsert))
        .await
        .map_err(|failed| failed.reason)?;
    let person = PersonId::new(DOMAIN, PSEUDONYM)?;
    let created = first.ehr_of(&person).await?.ok_or("the EHR is bound")?;
    let found = client
        .ehr_by_subject(&SubjectId::new(PSEUDONYM)?, &SubjectNamespace::new(DOMAIN)?)
        .await?;
    let EhrGetBySubjectOutcome::Ok { body, .. } = found.outcome else {
        return Err("the CDR holds an EHR for the pseudonym".into());
    };
    assert_eq!(created.as_str(), body.ehr_id.value());
    let second = Arc::new(MemoryStore::default());
    for change in [Change::Upsert, Change::Remove] {
        handler(&second)
            .apply(&source(), &item("local-0001", change))
            .await
            .map_err(|failed| failed.reason)?;
    }
    assert_eq!(
        Some(created),
        second.ehr_of(&person).await?,
        "a replica with an empty identity map finds the one EHR and creates none"
    );
    Ok(())
}
