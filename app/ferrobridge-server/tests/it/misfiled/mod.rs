// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! After an undone merge: what stands in the record of another person is
//! found, waits for a person, and moves without ever standing in no record.
//!
//! One stub is the patient index and the CDR at once and keeps what was
//! committed, so a case reads what each record holds after every step. The
//! map and the queue are a real PostgreSQL, so the cases run only when
//! `FERROBRIDGE_E2E=1` admits the harness. Every number, id and value is
//! invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

mod passed_on;
mod proven;
mod wire;

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ferrobridge_operator_api::failures::{Checked, FailureSummary, Lane, State};
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::facade::ingest::{Cause, Ingested, Refused, UnmappedEntries};
use ferrobridge_server::facade::{Facade, programs};
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::identity::state::StateStore;
use ferrobridge_server::identity::store::Store as _;
use ferrobridge_server::misfiled::carry::CarryError;
use ferrobridge_server::misfiled::{MISFILED, MIXED, Misfiled, NOT_KEPT, Scope};
use ferrobridge_server::retry::{Decided, Decision};
use ferrobridge_server::store::Store;
use ferrobridge_testkit::containers::Postgres;
use ihe_iti::pixm::identifier::SourceIdentifier;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers};

use crate::facade::{client, ehr_body, settings};
use crate::ingest::{bundle, numbered, observation};

/// The mapping set of the ingest suite: one Observation context.
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/ingest_fixtures");

/// The domain every number of the cases is in.
const DOMAIN: &str = "http://example.org/fhir/sid/ferrobridge-subject";

/// The number of the person who survives the merge, and their record.
const A: (&str, &str) = ("synthetic-number-a", "aaaaaaaa-0000-4000-8000-000000000001");

/// The number of the person who is merged, and their record.
const B: (&str, &str) = ("synthetic-number-b", "bbbbbbbb-0000-4000-8000-000000000002");

/// Who decides in the cases, and why.
const DECIDED: (&str, &str) = ("operator-test", "two persons after all");

/// The versions of one composition, each with its data, `None` for a
/// deletion.
type Versions = Vec<(String, Option<Value>)>;

/// The pseudonym domain of the index.
const PSEUDONYMS: &str = "http://example.org/fhir";

/// Who the index says the number of [`B`] is.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Second {
    /// A person of their own.
    #[default]
    Apart,
    /// The person of [`A`], since a merge.
    Merged,
    /// Nobody, since a deletion.
    Deleted,
}

/// How the patient index answers who a number is.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Index {
    /// Every question, and it tells of a merge.
    #[default]
    Whole,
    /// Every question, and it tells of no merge: its answer for the second number names the first
    /// person alone, as it does while that is a number of theirs.
    WithoutMerges,
    /// No question by pseudonym.
    ByNumberAlone,
    /// Nothing.
    Off,
}

/// What the patient index and the CDR hold.
#[derive(Debug, Default)]
struct World {
    /// Who the second number is in the index.
    second: Second,
    /// How the index answers.
    index: Index,
    /// The record and the versions of each composition, by container.
    compositions: BTreeMap<String, (String, Versions)>,
    /// The record and the version of each contribution, by its uid.
    contributions: BTreeMap<String, (String, String)>,
    /// The audits' descriptions, in commit order.
    told: Vec<String>,
    /// What an administrator of the CDR wrote in the audit of a version.
    descriptions: BTreeMap<String, String>,
    /// How many deletions the CDR still refuses.
    refuses_deletions: u32,
    /// Whether the CDR takes the next contribution and loses the answer.
    loses_an_answer: bool,
    /// The versions that are not complete, each with the code of its state.
    states: BTreeMap<String, &'static str>,
}

/// The stub, which shares the world with its case.
#[derive(Clone)]
struct Stub(Arc<Mutex<World>>);

impl Stub {
    /// Returns the world.
    fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns the containers `ehr` holds a composition in that is not
    /// deleted.
    fn standing(&self, ehr: &str) -> BTreeSet<String> {
        self.world()
            .compositions
            .iter()
            .filter(|(_, (held, versions))| {
                held == ehr && versions.last().is_some_and(|(_, data)| data.is_some())
            })
            .map(|(container, _)| container.clone())
            .collect()
    }

    /// Commits `data` in `ehr` as somebody else than the bridge, after
    /// `container` when one is given, and returns its container.
    fn written_by_another(&self, ehr: &str, container: Option<&str>, data: Value) -> String {
        let mut world = self.world();
        let container = container.map_or_else(fresh, str::to_owned);
        let (_, versions) = world
            .compositions
            .entry(container.clone())
            .or_insert_with(|| (ehr.to_owned(), Vec::new()));
        let next = versions.len() + 1;
        versions.push((format!("{container}::cdr.test::{next}"), Some(data)));
        container
    }

    /// Takes the contribution `body` in `ehr`.
    fn take(&self, ehr: &str, body: &Value) -> ResponseTemplate {
        let mut world = self.world();
        let sent = &body["versions"][0];
        let data = sent.get("data").filter(|data| !data.is_null()).cloned();
        if data.is_none() && world.refuses_deletions > 0 {
            world.refuses_deletions -= 1;
            return refused(409, "the synthetic CDR refuses this deletion");
        }
        let preceding = sent["preceding_version_uid"]["value"].as_str();
        let container = preceding.map_or_else(fresh, |version| {
            version.split("::").next().unwrap_or_default().to_owned()
        });
        let (_, versions) = world
            .compositions
            .entry(container.clone())
            .or_insert_with(|| (ehr.to_owned(), Vec::new()));
        if versions.last().map(|(version, _)| version.as_str()) != preceding {
            return refused(409, "the synthetic CDR holds another latest version");
        }
        let version = format!("{container}::cdr.test::{}", versions.len() + 1);
        versions.push((version.clone(), data));
        let uid = body["uid"]["value"]
            .as_str()
            .map_or_else(fresh, str::to_owned);
        world
            .contributions
            .insert(uid.clone(), (ehr.to_owned(), version.clone()));
        if let Some(told) = sent["commit_audit"]["description"]["value"].as_str() {
            world.told.push(told.to_owned());
        }
        if std::mem::take(&mut world.loses_an_answer) {
            return ResponseTemplate::new(502);
        }
        crate::facade::stub::contribution_created(&uid, &[&version])
    }

    /// Answers the read of the composition `uid` of `ehr`.
    fn composition(&self, ehr: &str, uid: &str) -> ResponseTemplate {
        let world = self.world();
        let container = uid.split("::").next().unwrap_or_default();
        let Some((held, versions)) = world.compositions.get(container) else {
            return refused(404, "the synthetic CDR holds no such composition");
        };
        let found = if uid == container {
            versions.last()
        } else {
            versions.iter().find(|(version, _)| version == uid)
        };
        match found {
            Some((version, Some(data))) if held == ehr => {
                let mut data = data.clone();
                data["uid"] = json!({"_type": "OBJECT_VERSION_ID", "value": version});
                ResponseTemplate::new(200)
                    .insert_header("ETag", format!("W/\"{version}\""))
                    .insert_header("Content-Type", "application/json")
                    .set_body_string(data.to_string())
            }
            Some((_, None)) if held == ehr => ResponseTemplate::new(204),
            _ => refused(404, "the synthetic CDR holds no such composition"),
        }
    }

    /// Answers the read of the latest version of the composition `container`
    /// of `ehr` as a `VERSION`.
    fn version(&self, ehr: &str, container: &str) -> ResponseTemplate {
        let world = self.world();
        let Some((version, data)) = world
            .compositions
            .get(container)
            .filter(|(held, _)| held == ehr)
            .and_then(|(_, versions)| versions.last())
        else {
            return refused(404, "the synthetic CDR holds no such composition");
        };
        let state = match data {
            None => "523",
            Some(_) => world.states.get(version).copied().unwrap_or("532"),
        };
        let mut data = data.clone();
        if let Some(data) = &mut data {
            data["uid"] = json!({"_type": "OBJECT_VERSION_ID", "value": version});
        }
        ferrobridge_testkit::stubs::its_rest::retrieved(
            &ferrobridge_testkit::stubs::its_rest::version_body(
                version,
                state,
                "2026-12-25T09:00:00Z",
                data.as_ref(),
            ),
        )
    }

    /// Answers the read of the contribution `uid` of `ehr`.
    fn contribution(&self, ehr: &str, uid: &str) -> ResponseTemplate {
        match self.world().contributions.get(uid) {
            Some((held, version)) if held == ehr => ResponseTemplate::new(200)
                .insert_header("Content-Type", "application/json")
                .set_body_string(ferrobridge_testkit::stubs::its_rest::contribution_body(
                    uid,
                    &[version],
                )),
            _ => refused(404, "the synthetic CDR holds no such contribution"),
        }
    }

    /// Moves `container` to `ehr` as an administrator of the CDR does, and
    /// returns the version it has there.
    fn moved_by_an_administrator(&self, container: &str, ehr: &str) -> String {
        let data = self.world().compositions[container]
            .1
            .last()
            .and_then(|(_, data)| data.clone())
            .expect("the composition stands");
        let copy = self.written_by_another(ehr, None, data);
        let version = format!("{copy}::cdr.test::1");
        let mut world = self.world();
        let (_, versions) = world.compositions.get_mut(container).expect("it is held");
        let deleted = format!("{container}::cdr.test::{}", versions.len() + 1);
        versions.push((deleted.clone(), None));
        world.descriptions.insert(
            deleted,
            format!("Moved after an undone merge to {version}. theirs"),
        );
        version
    }

    /// Answers the revision history of the composition `container`.
    fn history(&self, container: &str) -> ResponseTemplate {
        let world = self.world();
        let versions: Vec<(&str, &str)> = world.compositions[container]
            .1
            .iter()
            .map(|(version, _)| (version.as_str(), "2026-12-25T09:00:00Z"))
            .collect();
        let body = ferrobridge_testkit::stubs::its_rest::revision_history_body(&versions);
        let mut body: Value = serde_json::from_str(&body).expect("the history is JSON");
        for item in body["items"].as_array_mut().into_iter().flatten() {
            let version = item["version_id"]["value"].as_str().unwrap_or_default();
            if let Some(told) = world.descriptions.get(version) {
                item["audits"][0]["description"] = json!({"_type": "DV_TEXT", "value": told});
            }
        }
        ResponseTemplate::new(200)
            .insert_header("Content-Type", "application/json")
            .set_body_string(body.to_string())
    }

    /// Answers who the number of an ITI-83 query is.
    fn person(&self, body: &Value) -> ResponseTemplate {
        if self.world().index == Index::Off {
            return ResponseTemplate::new(503);
        }
        let by_pseudonym = body.to_string().contains(&format!("\"{PSEUDONYMS}|"));
        if by_pseudonym && self.world().index == Index::ByNumberAlone {
            return ResponseTemplate::new(400)
                .insert_header("Content-Type", "application/fhir+json")
                .set_body_raw(
                    json!({"resourceType": "OperationOutcome", "issue": [{
                        "severity": "error", "code": "code-invalid"}]})
                    .to_string(),
                    "application/fhir+json",
                );
        }
        let asked = body["parameter"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|parameter| parameter["name"] == "sourceIdentifier")
            .and_then(|parameter| parameter["valueString"].as_str())
            .unwrap_or_default();
        let second = self.world().second;
        if asked.ends_with(B.0) && second == Second::Deleted {
            return ResponseTemplate::new(404)
                .insert_header("Content-Type", "application/fhir+json")
                .set_body_raw(
                    json!({"resourceType": "OperationOutcome", "issue": [{
                        "severity": "error", "code": "not-found",
                        "diagnostics": "sourceIdentifier Patient Identifier not found"}]})
                    .to_string(),
                    "application/fhir+json",
                );
        }
        let person = if asked.ends_with(B.0) && second == Second::Apart {
            B.0
        } else {
            A.0
        };
        // NOTE: PIXm 3.1.0 §2:3.83.4.2.2.1: the answer never repeats the identifier it was asked
        // with, so a person with no other pseudonym is known and has none in it.
        if by_pseudonym && asked.ends_with(person) {
            return ResponseTemplate::new(200)
                .set_body_raw(r#"{"resourceType":"Parameters"}"#, "application/fhir+json");
        }
        if second == Second::Merged && self.world().index != Index::WithoutMerges {
            return crate::support::merged_answer(PSEUDONYMS, (A.0, B.0));
        }
        crate::support::pseudonym_answer(PSEUDONYMS, person)
    }
}

impl wiremock::Respond for Stub {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        let path: Vec<&str> = request.url.path().trim_matches('/').split('/').collect();
        match (request.method.as_str(), path.as_slice()) {
            ("POST", ["pix", ..]) => self.person(&body),
            ("GET", ["definition", ..]) => ResponseTemplate::new(200)
                .insert_header("Content-Type", "application/xml")
                .set_body_string(ferrobridge_testkit::fixtures::DIAGNOSE_OPT),
            ("GET", ["ehr"]) => {
                let query = request.url.query().unwrap_or_default();
                let ehr = if query.contains(B.0) { B.1 } else { A.1 };
                ResponseTemplate::new(200)
                    .set_body_string(ehr_body().replace(crate::facade::EHR_ID, ehr))
            }
            ("POST", ["ehr", ehr, "contribution"]) => self.take(ehr, &body),
            ("GET", ["ehr", ehr, "contribution", uid]) => self.contribution(ehr, uid),
            ("GET", ["ehr", ehr, "composition", uid]) => self.composition(ehr, uid),
            ("GET", ["ehr", ehr, "versioned_composition", uid, "version"]) => {
                self.version(ehr, uid)
            }
            ("GET", ["ehr", _, "versioned_composition", uid, "revision_history"]) => {
                self.history(uid)
            }
            ("POST", ["query", "aql"]) => {
                let ehr = body["query_parameters"]["ehr_id"]
                    .as_str()
                    .unwrap_or_default();
                let rows: Vec<Value> = self
                    .standing(ehr)
                    .into_iter()
                    .map(|container| json!([format!("{container}::cdr.test::1"), null]))
                    .collect();
                ResponseTemplate::new(200)
                    .insert_header("Content-Type", "application/json")
                    .set_body_string(json!({"q": body["q"], "rows": rows}).to_string())
            }
            _ => ResponseTemplate::new(501),
        }
    }
}

/// Returns the CDR's refusal with `status`.
fn refused(status: u16, message: &str) -> ResponseTemplate {
    ResponseTemplate::new(status)
        .insert_header("Content-Type", "application/json")
        .set_body_string(json!({"message": message}).to_string())
}

/// Returns a fresh uid.
#[expect(
    clippy::disallowed_methods,
    reason = "a synthetic uid keys no index, a random version 4 UUID"
)]
fn fresh() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string()
}

/// Everything one case drives.
struct Case {
    /// The state store.
    store: Store,
    /// Its database, kept alive.
    _postgres: Postgres,
    /// The stub's server, kept alive.
    _server: MockServer,
    /// The patient index and the CDR.
    stub: Stub,
    /// The facade messages are stored through.
    facade: Arc<Facade>,
    /// The identity map.
    map: StateStore,
    /// What is tested.
    misfiled: Misfiled,
    /// The failures queue.
    queue: Queue,
}

impl Case {
    /// Returns a case over an empty world, `None` unless the harness is
    /// admitted.
    async fn start() -> Result<Option<Self>, Box<dyn Error>> {
        let Some((postgres, store)) = crate::store::sealed_store().await? else {
            return Ok(None);
        };
        let server = MockServer::start().await;
        let stub = Stub(Arc::default());
        Mock::given(matchers::any())
            .respond_with(stub.clone())
            .with_priority(1)
            .mount(&server)
            .await;
        let set = programs::read_set(std::path::Path::new(FIXTURES))?;
        let sets = std::slice::from_ref(&set);
        let templates = programs::fetch_templates(sets, &client(&server), None).await?;
        let compiled = programs::compile_sets(sets, &templates)?;
        let map = StateStore::open(&store).await?;
        let settings = crate::support::served_identity(&server, settings()).await;
        let facade = Arc::new(Facade::new(
            compiled,
            Arc::new(map.clone()),
            client(&server),
            settings,
        ));
        Ok(Some(Self {
            misfiled: Misfiled::open(Arc::clone(&facade), &store).await?,
            queue: Queue::new(store.pool().clone()),
            store,
            _postgres: postgres,
            _server: server,
            stub,
            facade,
            map,
        }))
    }

    /// Merges the two persons in the index, or undoes it.
    fn merge(&self, merged: bool) {
        self.stub.world().second = if merged {
            Second::Merged
        } else {
            Second::Apart
        };
    }

    /// Stores the result the message `control` sends under `number`, and
    /// returns its container.
    async fn result(&self, number: &str, control: &str) -> Result<String, Box<dyn Error>> {
        let ingested = self
            .send(number, control)
            .await
            .map_err(|refused| format!("the message was refused: {refused:?}"))?;
        let entry = ingested.committed().next().ok_or("nothing was stored")?;
        Ok(entry.version.versioned_object_id().value().to_owned())
    }

    /// Sends the message `control` with one result under `number`.
    async fn send(&self, number: &str, control: &str) -> Result<Ingested, Refused> {
        let sent = bundle(&observation())
            .to_serde_json(&mut fhir_types::codec::Path::root("Bundle"))
            .expect("the Bundle is JSON")
            .to_string()
            .replace("synthetic-subject-0001", number);
        let sent: Value = serde_json::from_str(&sent).expect("the Bundle reads");
        self.facade
            .ingest(self.facade.client().clone())
            .ingest_bundle(
                &fhir_types::codec::Value::from_serde_json(sent),
                UnmappedEntries::SkipAndCount,
                &numbered(control, control.as_bytes()),
            )
            .await
    }

    /// Returns the open entries of the lane.
    async fn open(&self) -> Result<Vec<FailureSummary>, Box<dyn Error>> {
        let page = self
            .queue
            .page(&Filter {
                states: vec![State::NeedsDecision],
                lane: Some(Lane::PatientRecord),
                limit: 50,
                ..Filter::default()
            })
            .await?;
        Ok(page.failures)
    }

    /// Returns the record key of the one open entry with `reason_code`.
    async fn entry(&self, reason_code: &str) -> Result<(u64, String), Box<dyn Error>> {
        let open = self.open().await?;
        let found: Vec<u64> = open
            .iter()
            .filter(|failure| failure.reason_code == reason_code)
            .map(|failure| failure.id)
            .collect();
        let [id] = found.as_slice() else {
            return Err(format!("one open {reason_code}, found {open:?}").into());
        };
        let targets = self.queue.targets(&[*id]).await?;
        let target = targets.first().ok_or("the entry is there")?;
        Ok((*id, target.record_key.clone()))
    }

    /// Returns a case where a result of the merged person came in during the
    /// merge, the merge was undone, and the check has run: the container of
    /// that result.
    async fn undone(&self) -> Result<String, Box<dyn Error>> {
        self.result(A.0, "A-1").await?;
        self.merge(true);
        let misfiled = self.result(B.0, "B-1").await?;
        assert!(
            self.stub.standing(A.1).contains(&misfiled),
            "the merged number leads to the survivor's record"
        );
        self.merge(false);
        self.misfiled.check(Scope::Reached(&[])).await?;
        Ok(misfiled)
    }
}

#[tokio::test]
async fn a_result_that_came_in_during_the_merge_is_found_and_moved() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let own = case.result(A.0, "A-1").await?;
    let before = case.result(B.0, "B-0").await?;
    case.merge(true);
    let during = case.result(B.0, "B-1").await?;
    let checked = case.misfiled.check(Scope::Reached(&[])).await?;
    assert_eq!(
        (0, 0),
        (checked.misfiled, checked.mixed),
        "a merge that stands puts nothing on the list"
    );
    assert_eq!(Vec::<FailureSummary>::new(), case.open().await?);

    case.merge(false);
    let checked = case.misfiled.check(Scope::Reached(&[])).await?;
    assert_eq!(
        Checked {
            records: 2,
            misfiled: 1,
            mixed: 0,
            passed_on: 0,
            undecided: 0
        },
        checked
    );
    let (id, key) = case.entry(MISFILED).await?;
    let entry = case.queue.one(id).await?.ok_or("the entry")?;
    assert_eq!(Some(during.as_str()), entry.composition.as_deref());
    let shown = serde_json::to_string(&entry)?;
    assert!(
        !shown.contains(A.0) && !shown.contains(B.0),
        "an entry names no number and no pseudonym: {shown}"
    );
    assert_eq!(
        BTreeSet::from([own.clone(), during.clone()]),
        case.stub.standing(A.1),
        "nothing is moved by itself"
    );

    let moved = case.misfiled.carry(&key, DECIDED).await?;

    let copy = moved.to.split("::").next().unwrap_or_default().to_owned();
    assert_eq!(BTreeSet::from([own]), case.stub.standing(A.1));
    assert_eq!(
        BTreeSet::from([before, copy.clone()]),
        case.stub.standing(B.1)
    );
    let told = case.stub.world().told.clone();
    assert_eq!(
        vec![
            format!(
                "Moved after an undone merge from {}. {}",
                moved.from, DECIDED.1
            ),
            format!("Moved after an undone merge to {}. {}", moved.to, DECIDED.1),
        ],
        told,
        "both audits name the reason and the other version"
    );
    assert_eq!(Vec::<FailureSummary>::new(), case.open().await?);
    let entry = case.queue.one(id).await?.ok_or("the entry")?;
    assert_eq!(State::Resolved, entry.summary.state);
    assert_eq!(
        Some(DECIDED.0),
        entry.history.last().and_then(|step| step.by.as_deref())
    );
    assert!(case.map.numbers_of(&during).await?.is_empty());
    assert_eq!(1, case.map.numbers_of(&copy).await?.len());

    let again = case
        .send(B.0, "B-1")
        .await
        .map_err(|refused| format!("the repeat was refused: {refused:?}"))?;
    let stands: Vec<&str> = again
        .committed()
        .map(|entry| entry.version.value())
        .collect();
    assert_eq!(
        vec![moved.to.as_str()],
        stands,
        "the message sent again finds the composition where it is now"
    );
    Ok(())
}

#[tokio::test]
async fn the_same_undo_twice_makes_one_entry_and_a_new_merge_closes_it()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    case.undone().await?;
    let number = SourceIdentifier::new(DOMAIN, B.0.into())?;
    let named = Scope::Under(std::slice::from_ref(&number));
    assert_eq!(1, case.misfiled.check(named).await?.misfiled);
    assert_eq!(1, case.misfiled.check(named).await?.misfiled);
    let (id, key) = case.entry(MISFILED).await?;
    let entry = case.queue.one(id).await?.ok_or("the entry")?;
    assert_eq!(
        1, entry.summary.tries,
        "a message sent again changes nothing"
    );

    case.merge(true);
    assert!(
        matches!(
            case.misfiled.carry(&key, DECIDED).await,
            Err(CarryError::NoLonger)
        ),
        "the index is asked again before a move"
    );
    case.misfiled.check(named).await?;
    assert!(case.open().await?.is_empty(), "it stands right again");
    Ok(())
}

#[tokio::test]
async fn a_dismissed_entry_stays_away_and_leaves_the_composition() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let misfiled = case.undone().await?;
    let (_, key) = case.entry(MISFILED).await?;
    let mut transaction = case.queue.begin().await?;
    ferrobridge_server::failures::decided(
        &mut transaction,
        (Lane::PatientRecord, &key),
        &Decided {
            decision: Decision::Discard,
            by: String::from(DECIDED.0),
            reason: String::from("it stands right"),
        },
    )
    .await?;
    transaction.commit().await?;
    case.misfiled.check(Scope::Reached(&[])).await?;
    assert_eq!(Vec::<FailureSummary>::new(), case.open().await?);
    assert!(case.stub.standing(A.1).contains(&misfiled));
    assert!(!case.map.awaits_decision(&misfiled).await?);
    Ok(())
}

#[tokio::test]
async fn a_refused_deletion_leaves_both_and_the_next_try_ends_the_move()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let misfiled = case.undone().await?;
    let (id, key) = case.entry(MISFILED).await?;
    case.stub.world().refuses_deletions = 1;
    let stopped = case.misfiled.carry(&key, DECIDED).await;
    assert!(
        matches!(stopped, Err(CarryError::Refused { .. })),
        "{stopped:?}"
    );
    assert!(case.stub.standing(A.1).contains(&misfiled));
    assert_eq!(1, case.stub.standing(B.1).len());
    let entry = case.queue.one(id).await?.ok_or("the entry")?;
    assert_eq!(State::NeedsDecision, entry.summary.state);
    assert!(
        entry.summary.reason.contains("refuses this deletion"),
        "the entry says where it stopped: {}",
        entry.summary.reason
    );
    assert!(case.map.awaits_decision(&misfiled).await?);
    case.misfiled.check(Scope::Reached(&[])).await?;
    assert_eq!(1, case.open().await?.len(), "a check leaves the move alone");

    case.misfiled.carry(&key, DECIDED).await?;
    assert!(!case.stub.standing(A.1).contains(&misfiled));
    assert_eq!(1, case.stub.standing(B.1).len(), "no second copy is made");
    assert_eq!(Vec::<FailureSummary>::new(), case.open().await?);
    Ok(())
}

#[tokio::test]
async fn a_copy_whose_answer_was_lost_is_found_again() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let misfiled = case.undone().await?;
    let (_, key) = case.entry(MISFILED).await?;
    case.stub.world().loses_an_answer = true;
    let stopped = case.misfiled.carry(&key, DECIDED).await;
    assert!(
        matches!(stopped, Err(CarryError::Cdr { .. })),
        "{stopped:?}"
    );
    assert_eq!(1, case.stub.standing(B.1).len(), "the CDR took the copy");
    case.misfiled.carry(&key, DECIDED).await?;
    assert_eq!(1, case.stub.standing(B.1).len(), "and holds it once");
    assert!(!case.stub.standing(A.1).contains(&misfiled));
    Ok(())
}

#[tokio::test]
async fn a_version_written_after_the_copy_goes_along() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let misfiled = case.undone().await?;
    let (_, key) = case.entry(MISFILED).await?;
    case.stub.world().refuses_deletions = 1;
    assert!(case.misfiled.carry(&key, DECIDED).await.is_err());
    let mut corrected = case.stub.world().compositions[&misfiled].1[0]
        .1
        .clone()
        .ok_or("the first version holds data")?;
    corrected["name"]["value"] = json!("corrected");
    case.stub
        .written_by_another(A.1, Some(&misfiled), corrected);
    let moved = case.misfiled.carry(&key, DECIDED).await?;
    assert!(
        moved.from.ends_with("::2") && moved.to.ends_with("::2"),
        "{moved:?}"
    );
    let world = case.stub.world();
    let copy = moved.to.split("::").next().unwrap_or_default();
    let held = world.compositions[copy]
        .1
        .last()
        .and_then(|(_, data)| data.clone());
    assert_eq!(
        Some(json!("corrected")),
        held.map(|data| data["name"]["value"].clone())
    );
    Ok(())
}

#[tokio::test]
async fn a_composition_of_both_persons_is_listed_and_never_moved() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    case.result(A.0, "A-1").await?;
    case.merge(true);
    let shared = case.result(B.0, "B-1").await?;
    let binding = ferrobridge_server::identity::record::CompositionBinding {
        ehr_id: String::from(A.1),
        versioned_object_uid: shared.clone(),
        template_id: String::from("ferrobridge.diagnose.v1"),
        resource_type: String::from("Observation"),
        entry_path: String::from("/content[0]"),
        split: 0,
        context: String::from("synthetic"),
        derivation: None,
        created: None,
    };
    let corrected_under = SourceIdentifier::new(DOMAIN, A.0.into())?;
    case.map
        .record_number(&binding, &corrected_under.clone().into())
        .await?;
    case.merge(false);
    assert_eq!(1, case.misfiled.check(Scope::Reached(&[])).await?.mixed);
    let (_, key) = case.entry(MIXED).await?;
    assert!(matches!(
        case.misfiled.carry(&key, DECIDED).await,
        Err(CarryError::NotMovable)
    ));
    assert!(case.stub.standing(A.1).contains(&shared));
    Ok(())
}

#[tokio::test]
async fn what_a_person_wrote_in_the_cdr_is_named_and_never_moved() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let written = case.stub.written_by_another(A.1, None, json!({}));
    let misfiled = case.undone().await?;
    let (id, key) = case.entry(NOT_KEPT).await?;
    let entry = case.queue.one(id).await?.ok_or("the entry")?;
    let named = serde_json::to_string(&entry.history)?;
    assert!(
        named.contains(&written) && !named.contains(&misfiled),
        "{named}"
    );
    assert!(matches!(
        case.misfiled.carry(&key, DECIDED).await,
        Err(CarryError::NotMovable)
    ));
    assert!(case.stub.standing(A.1).contains(&written));
    Ok(())
}

/// A copy is committed as finished, and it would leave the finished version
/// below the draft behind (#3248).
#[tokio::test]
async fn a_composition_somebody_is_writing_waits_to_be_moved() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let misfiled = case.undone().await?;
    let (_, key) = case.entry(MISFILED).await?;
    let half = case.stub.world().compositions[&misfiled].1[0]
        .1
        .clone()
        .ok_or("the first version holds data")?;
    case.stub.written_by_another(A.1, Some(&misfiled), half);
    let draft = format!("{misfiled}::cdr.test::2");
    case.stub.world().states.insert(draft.clone(), "553");
    assert!(matches!(
        case.misfiled.carry(&key, DECIDED).await,
        Err(CarryError::Draft)
    ));
    assert!(case.stub.standing(A.1).contains(&misfiled));
    assert!(case.stub.standing(B.1).is_empty(), "nothing is copied");

    case.stub.world().states.remove(&draft);
    let moved = case.misfiled.carry(&key, DECIDED).await?;
    assert_eq!(
        draft, moved.from,
        "it moves once its author has finished it"
    );
    Ok(())
}

/// Its copy would be current in the other record, and nobody decided that it holds (#3905).
#[tokio::test]
async fn a_composition_marked_inactive_waits_to_be_moved() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let misfiled = case.undone().await?;
    let (_, key) = case.entry(MISFILED).await?;
    let latest = format!("{misfiled}::cdr.test::1");
    case.stub.world().states.insert(latest.clone(), "800");
    let refused = case.misfiled.carry(&key, DECIDED).await;
    assert!(
        refused.is_err_and(|why| why.to_string().contains("no longer valid for use")),
        "the operator is told why"
    );
    assert!(case.stub.standing(A.1).contains(&misfiled));
    assert!(case.stub.standing(B.1).is_empty(), "nothing is copied");

    case.stub.world().states.remove(&latest);
    let moved = case.misfiled.carry(&key, DECIDED).await?;
    assert_eq!(latest, moved.from, "it moves once it is complete again");
    Ok(())
}

#[tokio::test]
async fn a_change_waits_until_a_person_decided() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let misfiled = case.undone().await?;
    let container = [HierObjectId::new(&misfiled)?];
    let ehr = EhrId::new(A.1)?;
    let ingest = case.facade.ingest(case.facade.client().clone());
    let refused = ingest.withdraw(&ehr, &container).await;
    assert_eq!(
        Some(Some(Cause::AwaitsDecision)),
        refused.err().map(|refused| refused.cause())
    );
    assert!(case.stub.standing(A.1).contains(&misfiled));
    Ok(())
}

#[tokio::test]
async fn a_composition_an_administrator_moved_in_the_cdr_is_followed_and_not_moved_twice()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let misfiled = case.undone().await?;
    let (_, key) = case.entry(MISFILED).await?;
    let theirs = case.stub.moved_by_an_administrator(&misfiled, B.1);
    let moved = case.misfiled.carry(&key, DECIDED).await?;
    assert_eq!(theirs, moved.to);
    assert_eq!(1, case.stub.standing(B.1).len(), "no second copy is made");
    assert_eq!(Vec::<FailureSummary>::new(), case.open().await?);
    let copy = theirs.split("::").next().unwrap_or_default();
    assert_eq!(1, case.map.numbers_of(copy).await?.len());
    Ok(())
}

#[tokio::test]
async fn a_composition_somebody_deleted_in_the_cdr_closes_its_entry() -> Result<(), Box<dyn Error>>
{
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let misfiled = case.undone().await?;
    let (_, key) = case.entry(MISFILED).await?;
    {
        let mut world = case.stub.world();
        let (_, versions) = world.compositions.get_mut(&misfiled).ok_or("it is held")?;
        versions.push((format!("{misfiled}::cdr.test::2"), None));
    }
    assert!(matches!(
        case.misfiled.carry(&key, DECIDED).await,
        Err(CarryError::Gone)
    ));
    assert_eq!(BTreeSet::new(), case.stub.standing(B.1));
    assert_eq!(Vec::<FailureSummary>::new(), case.open().await?);
    case.misfiled.check(Scope::Reached(&[])).await?;
    assert_eq!(
        Vec::<FailureSummary>::new(),
        case.open().await?,
        "the next check does not list what is gone"
    );
    Ok(())
}

#[tokio::test]
async fn a_check_that_ends_after_a_move_opens_no_entry_for_what_was_moved()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    case.undone().await?;
    let (_, key) = case.entry(MISFILED).await?;
    let pool = case.store.pool();
    let mut held = pool.begin().await?;
    StateStore::one_check_of(&mut held, A.1).await?;
    let late = async {
        case.misfiled.check(Scope::Reached(&[])).await?;
        Ok::<(), Box<dyn Error>>(())
    };
    let moved = async {
        while !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE locktype = 'advisory' \
             AND NOT granted AND database = (SELECT oid FROM pg_database WHERE datname = current_database()))",
        )
        .fetch_one(pool)
        .await?
        {
            tokio::task::yield_now().await;
        }
        case.misfiled.carry(&key, DECIDED).await?;
        held.commit().await?;
        Ok(())
    };
    tokio::try_join!(late, moved)?;
    assert_eq!(Vec::<FailureSummary>::new(), case.open().await?);
    assert_eq!(1, case.stub.standing(B.1).len(), "it stands there once");
    Ok(())
}
