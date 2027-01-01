// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the reference CDR holds after a document or a vaccination came again,
//! for patients who each have a record of their own. The cases run only when
//! `FERROBRIDGE_E2E=1` admits the harness.

use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_operator_api::failures::{FailureSummary, State};
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::{Facade, Settings, programs, search};
use ferrobridge_server::failures;
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::identity::document::Documents;
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::placed::{self, Issuer, Key};
use ferrobridge_server::identity::store::{MemoryStore, Store};
use ferrobridge_server::mappings::shipped::provision::Keeper;
use ferrobridge_server::mappings::shipped::{Library, Shipped};
use ferrobridge_server::retry::{Decided, Decision};
use ferrobridge_server::sources::Source;
use ferrobridge_server::terminology::Translator;
use ferrobridge_testkit::containers;
use http::{Request, StatusCode};
use ihe_atna::user::OnBehalfOf;
use openehr_mapping_core::composition::filled::Stated;
use serde_json::{Value, json};

use super::{
    DOCUMENTS, INFLUENZA, LETTER, Lane, PATIENT, PNEUMOCOCCAL, Set, VACCINATIONS, mdm, told, vxu,
};
use crate::hl7v2::Serving;

/// The patient the second record is of.
pub(super) const OTHER: &str = "synthetic-subject-0002";

/// The face over a CDR of its own.
pub(super) struct Record {
    /// The CDR, held so it keeps running.
    cdr: containers::Cdr,
    /// The identity source and the terminology server, held so they keep
    /// answering.
    pub(super) answering: (wiremock::MockServer, wiremock::MockServer),
    /// The facade the face stores through.
    pub(super) facade: Arc<Facade>,
    /// The face.
    pub(super) serving: Serving,
    /// The source its messages are tried as.
    source: Arc<Source>,
}

impl Record {
    /// Starts the CDR with the template of `set` and the face over it, `None`
    /// without the harness.
    pub(super) async fn open(set: Set) -> Result<Option<Self>, Box<dyn Error>> {
        Self::listing(set, None).await
    }

    /// Starts the same with the failures `queue`.
    pub(super) async fn listing(
        set: Set,
        queue: Option<Arc<Queue>>,
    ) -> Result<Option<Self>, Box<dyn Error>> {
        if !containers::e2e_enabled() {
            return Ok(None);
        }
        let cdr = containers::cdr().await?;
        let base = cdr.base_url().to_owned();
        Self::listing_at((cdr, &base), set, queue).await.map(Some)
    }

    /// Starts the same over `cdr`, which the bridge reaches at `url`.
    pub(super) async fn listing_at(
        (cdr, url): (containers::Cdr, &str),
        set: Set,
        queue: Option<Arc<Queue>>,
    ) -> Result<Self, Box<dyn Error>> {
        crate::facade_e2e::upload_published(cdr.base_url(), set.template).await?;
        let client = CdrClient::new(&CdrConfig::new(url.parse()?))?;
        let mappings = programs::read_set(std::path::Path::new(set.mappings))?;
        let sets = std::slice::from_ref(&mappings);
        let templates = programs::fetch_templates(sets, &client, None).await?;
        let compiled = programs::compile_sets(sets, &templates)?;
        let (lane, store) = (super::lane(), Arc::new(MemoryStore::default()));
        let searched = (compiled, search::Catalog::default());
        Self::over((cdr, client), searched, (lane, queue), store).await
    }

    /// Starts the same over the set `name` the server ships, whose templates the
    /// bridge stores in the CDR itself, with the failures `queue`.
    pub(super) async fn shipping(
        name: &str,
        queue: Option<Arc<Queue>>,
    ) -> Result<Option<Self>, Box<dyn Error>> {
        let lane = super::lane();
        Self::shipping_all(&[name], (lane, queue), Arc::new(MemoryStore::default())).await
    }

    /// Starts the same over each set of `names`, with the source of `lane` and the
    /// identity map `store`.
    pub(super) async fn shipping_all(
        names: &[&str],
        (lane, queue): (Lane, Option<Arc<Queue>>),
        store: Arc<dyn Store>,
    ) -> Result<Option<Self>, Box<dyn Error>> {
        if !containers::e2e_enabled() {
            return Ok(None);
        }
        let shipped = (names.iter())
            .map(|name| Shipped::named(name).ok_or("the set is shipped"))
            .collect::<Result<Vec<_>, _>>()?;
        let cdr = containers::cdr().await?;
        let client = CdrClient::new(&CdrConfig::new(cdr.base_url().parse()?))?;
        let sets = programs::read_sets(&shipped, None)?;
        let keeper = Keeper::new(Library::of(&sets)?, client.clone(), true);
        keeper.settle().await?;
        let library = Some(keeper.library());
        let templates = programs::fetch_templates(&sets, &client, library).await?;
        let compiled = programs::compile_sets(&sets, &templates)?;
        let catalog = search::load_sets(&shipped, None, &compiled)?;
        let started = Self::over((cdr, client), (compiled, catalog), (lane, queue), store).await;
        started.map(Some)
    }

    /// Starts the face over the mappings `compiled` and the CDR `client` calls.
    async fn over(
        (cdr, client): (containers::Cdr, CdrClient),
        (compiled, catalog): (programs::Programs, search::Catalog),
        (mut lane, queue): (Lane, Option<Arc<Queue>>),
        store: Arc<dyn Store>,
    ) -> Result<Self, Box<dyn Error>> {
        let (pix, subject) = crate::support::per_identifier(&[]).await;
        let (names, term) = crate::hl7v2::terminology_stub().await;
        let settings = Settings {
            base_url: String::from("http://ferrobridge.invalid/fhir"),
            ehr_policy: Policy::CreateOnFirstWrite,
            subject,
            system_id: String::from("ferrobridge.e2e"),
            language: String::from("en"),
            territory: String::from("GB"),
            ehr_status_system: None,
            custodian: crate::facade::custodian(),
        };
        let facade = Facade::new(compiled, store, client, settings)
            .with_search(catalog, search::Limits::default());
        let facade = Arc::new(facade.with_translator(Translator::new(Some(term))));
        lane.failures = queue;
        let source = crate::hl7v2::trial::source(&lane, true)?;
        let routes = lane.routes()?;
        let wiring = (lane.listeners, routes, lane.inbox, lane.failures);
        let serving = Serving::start_routed(Arc::clone(&facade), wiring, None).await?;
        Ok(Self {
            cdr,
            answering: (pix, names),
            facade,
            serving,
            source,
        })
    }

    /// Sends `message`, once a trial said the same, and asserts that its code is
    /// `expected`, naming the message by its control id and what its `ERR` say.
    async fn send(&self, expected: &str, message: &str) -> Result<(), Box<dyn Error>> {
        let control = message.split('|').nth(9).ok_or("a control id")?;
        let (code, errors) = self.answered(message).await?;
        assert_eq!(expected, code, "{control}: {errors:?}");
        Ok(())
    }

    /// Sends `message`, once a trial said the same, and returns its code and its
    /// `ERR` segments.
    pub(super) async fn answered(
        &self,
        message: &str,
    ) -> Result<(String, Vec<String>), Box<dyn Error>> {
        let tried = self
            .serving
            .face
            .try_message(&self.source, message.as_bytes(), &OnBehalfOf::System)
            .await?;
        let (code, errors) = told(&self.serving.send(message.as_bytes()).await?)?;
        assert_eq!(
            code != "AA",
            tried.refused.is_some(),
            "{tried:?}: {errors:?}"
        );
        Ok((code, errors))
    }

    /// Returns the rows the CDR answers `query` with.
    pub(super) async fn rows(&self, query: &str) -> Result<Vec<Value>, Box<dyn Error>> {
        let answered = reqwest::Client::new()
            .post(format!("{}/query/aql", self.cdr.base_url()))
            .json(&json!({ "q": query }))
            .send()
            .await?
            .error_for_status()?;
        let body: Value = answered.json().await?;
        Ok(body["rows"].as_array().ok_or("rows")?.clone())
    }

    /// Returns the one letter the CDR holds: its version, its status and its
    /// whole content.
    pub(super) async fn letter(&self) -> Result<(String, Vec<String>, String), Box<dyn Error>> {
        let query = "SELECT c/uid/value, c FROM EHR e CONTAINS COMPOSITION c";
        let rows = self.rows(query).await?;
        let [row] = rows.as_slice() else {
            return Err(format!("{} letters, not one", rows.len()).into());
        };
        let items = &row[1]["context"]["other_context"]["items"];
        let statuses = items
            .as_array()
            .ok_or("the context has items")?
            .iter()
            .filter(|item| item["archetype_node_id"] == "at0005")
            .filter_map(|item| item["value"]["defining_code"]["code_string"].as_str())
            .map(str::to_owned)
            .collect();
        let version = row[0].as_str().ok_or("a version")?.to_owned();
        Ok((version, statuses, row[1].to_string()))
    }

    /// Returns what the CDR says of who changed the composition of `version`, when and why.
    pub(super) async fn history(&self, version: &str) -> Result<String, Box<dyn Error>> {
        let query = "SELECT e/ehr_id/value FROM EHR e";
        let rows = self.rows(query).await?;
        let ehr = rows.first().and_then(|row| row[0].as_str());
        let container = version.split("::").next().ok_or("a container")?;
        let path = format!(
            "{}/ehr/{}/versioned_composition/{container}/revision_history",
            self.cdr.base_url(),
            ehr.ok_or("an EHR")?
        );
        let answered = reqwest::get(path).await?.error_for_status()?;
        Ok(answered.text().await?)
    }

    /// Returns the logical id of the one letter the bridge knows as `number`.
    async fn letter_id(&self, number: &str) -> Result<String, Box<dyn Error>> {
        let store: &dyn Store = self.facade.store();
        let sender = Issuer::Sender {
            application: "LAB",
            facility: "NORTHLAB",
        };
        let key = Key::of::<Documents>(store, sender, number);
        let row = placed::read::<Documents>(store, &key).await?;
        let known = row.ok_or("the number is known")?.record.documents;
        let [letter] = known.as_slice() else {
            return Err(format!("{} letters, not one", known.len()).into());
        };
        Ok(letter.reference.clone())
    }

    /// Returns the status a read of the one letter the bridge knows as `number` is answered with.
    pub(super) async fn given(&self, number: &str) -> Result<StatusCode, Box<dyn Error>> {
        let path = format!("/fhir/DocumentReference/{}", self.letter_id(number).await?);
        let app = crate::facade_e2e::app(&self.facade);
        let request = Request::get(path).body(Body::empty())?;
        Ok(crate::facade_e2e::call(app, request).await?.0)
    }

    /// Reads `path` as FHIR.
    pub(super) async fn read(&self, path: &str) -> Result<Value, Box<dyn Error>> {
        let request = Request::get(format!("/fhir/{path}")).body(Body::empty())?;
        let app = crate::facade_e2e::app(&self.facade);
        let (status, body) = crate::facade_e2e::call(app, request).await?;
        assert_eq!(StatusCode::OK, status, "{path}: {body}");
        Ok(body)
    }

    /// Corrects the vaccination that holds `from` by hand, so that it says `to`.
    pub(super) async fn correct(&self, from: &str, to: &str) -> Result<(), Box<dyn Error>> {
        self.stored_as((from, to), "532").await
    }

    /// Stores the vaccination that holds `from` again by hand, so that it says `to`, in the
    /// lifecycle `state`.
    pub(super) async fn stored_as(
        &self,
        (from, to): (&str, &str),
        state: &str,
    ) -> Result<(), Box<dyn Error>> {
        let query = "SELECT e/ehr_id/value, c/uid/value, c FROM EHR e CONTAINS COMPOSITION c";
        let rows = self.rows(query).await?;
        let row = rows
            .iter()
            .find(|row| row[2].to_string().contains(from))
            .ok_or("the vaccination stands")?;
        let ehr = row[0].as_str().ok_or("an EHR")?;
        let version = row[1].as_str().ok_or("a version")?;
        let container = version.split("::").next().ok_or("a container")?;
        let mut composition: Value = serde_json::from_str(&row[2].to_string().replace(from, to))?;
        composition
            .as_object_mut()
            .ok_or("a composition")?
            .remove("uid");
        reqwest::Client::new()
            .put(format!(
                "{}/ehr/{ehr}/composition/{container}",
                self.cdr.base_url()
            ))
            .header("If-Match", format!("\"{version}\""))
            .header(
                "openehr-version",
                format!("lifecycle_state.code_string=\"{state}\""),
            )
            .json(&composition)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    /// Deletes the composition of `version` in the EHR `ehr` by hand.
    pub(super) async fn delete(&self, ehr: &str, version: &str) -> Result<(), Box<dyn Error>> {
        reqwest::Client::new()
            .delete(format!(
                "{}/ehr/{ehr}/composition/{version}",
                self.cdr.base_url()
            ))
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    /// Returns how many compositions the CDR holds in each EHR, the most first.
    pub(super) async fn held(&self) -> Result<Vec<u64>, Box<dyn Error>> {
        let query = "SELECT e/ehr_id/value, c/uid/value FROM EHR e CONTAINS COMPOSITION c";
        let mut held = std::collections::BTreeMap::<String, u64>::new();
        for row in self.rows(query).await? {
            let ehr = row[0].as_str().ok_or("an EHR")?;
            *held.entry(ehr.to_owned()).or_default() += 1;
        }
        let mut held: Vec<u64> = held.into_values().collect();
        held.sort_unstable_by(|one, other| other.cmp(one));
        Ok(held)
    }
}

#[tokio::test]
async fn one_document_number_of_two_patients_is_a_letter_of_each() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    let letter = |control| mdm(control, ("DOC-0087", "", "AU"), &[LETTER]);
    let of_other = |control| letter(control).replace(PATIENT, OTHER);
    for message in [
        letter("M-1"),
        of_other("M-2"),
        letter("M-3"),
        of_other("M-4"),
    ] {
        record.send("AA", &message).await?;
    }
    assert_eq!(vec![1, 1], record.held().await?);
    let changed = letter("M-5").replace("Seen today.", "Seen yesterday.");
    record.send("AE", &changed).await?;
    assert_eq!(vec![1, 1], record.held().await?);
    record.serving.stop().await
}

#[tokio::test]
async fn one_order_number_of_two_patients_is_a_vaccination_of_each() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(VACCINATIONS).await? else {
        return Ok(());
    };
    for number in ["V-1", ""] {
        let list =
            |control: &str, doses: &[(&str, &[&str])]| vxu(&format!("{control}{number}"), doses);
        let one = (number, &[INFLUENZA][..]);
        let new = ("V-2", &[PNEUMOCOCCAL][..]);
        for message in [
            list("M-1", &[one]),
            list("M-2", &[one]).replace(PATIENT, OTHER),
            list("M-3", &[one]),
            list("M-4", &[one, new]),
            list("M-5", &[one]).replace(PATIENT, OTHER),
        ] {
            record.send("AA", &message).await?;
        }
        assert_eq!(vec![2, 1], record.held().await?);
    }
    record.serving.stop().await
}

/// A letter that is sent when it is dictated and again when it is signed is one
/// letter with two versions.
#[tokio::test]
async fn a_signed_letter_is_the_next_version_of_the_dictated_one() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    let signed_text = "OBX|1|TX|1^Findings^L||Seen today, no fever.||||||F";
    let draft = |control| mdm(control, ("DOC-0087", "", "DI"), &[LETTER]);
    let signed = |control| mdm(control, ("DOC-0087", "", "AU"), &[signed_text]);
    record.send("AA", &draft("M-1")).await?;
    let (first, status, text) = record.letter().await?;
    assert_eq!(vec!["DI"], status);
    record.send("AA", &signed("M-2")).await?;
    let (second, status, signed_as) = record.letter().await?;
    assert_eq!(vec!["AU"], status);
    assert_ne!(text, signed_as);
    let container = |version: &str| version.split("::").next().map(str::to_owned);
    assert_eq!(container(&first), container(&second), "one composition");
    assert!(first.ends_with("::1") && second.ends_with("::2"));
    // The draft arrives late, both come again, and other text needs a step forward.
    for (message, code) in [
        (draft("M-3"), "AA"),
        (signed("M-4"), "AA"),
        (mdm("M-5", ("DOC-0087", "", "AU"), &[LETTER]), "AE"),
        (signed("M-2"), "AA"),
    ] {
        record.send(code, &message).await?;
        assert_eq!(second, record.letter().await?.0, "{message}");
    }
    record
        .send("AA", &mdm("M-6", ("DOC-0087", "", "LA"), &[signed_text]))
        .await?;
    let (third, status, _) = record.letter().await?;
    assert_eq!(vec!["LA"], status);
    assert!(third.ends_with("::3"), "{third}");
    record.serving.stop().await
}

/// What was filled in gives way to what the signed letter states. A time that is
/// stated is never replaced by one nobody stated: the letter that leaves it out is
/// refused and the one that stands is unchanged.
#[tokio::test]
async fn a_signed_letter_states_what_the_dictated_one_left_open() -> Result<(), Box<dyn Error>> {
    const TIME: &str = "20261204095000+0100";
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    let written = |letter: String| {
        letter.replace(
            "NORTHLAB|||||||DOC",
            "NORTHLAB||||DR-2^Writer^Wim^^^^^^NORTHLAB|||DOC",
        )
    };
    let letter = |control, status| mdm(control, ("DOC-0087", "", status), &[LETTER]);
    record
        .send("AA", &letter("M-1", "DI").replace(TIME, ""))
        .await?;
    let stands: Value = serde_json::from_str(&record.letter().await?.2)?;
    assert_eq!(None, Stated::start_in(&stands), "{stands}");
    assert_eq!(None, Stated::of(&stands).value().get("composer"));
    record.send("AA", &written(letter("M-2", "PA"))).await?;
    let (version, _, text) = record.letter().await?;
    let stands: Value = serde_json::from_str(&text)?;
    assert!(Stated::start_in(&stands).is_some(), "{stands}");
    assert!(!text.contains("names no time"), "{stands}");
    let author = |held: &Value| held["composer"]["name"].as_str().map(str::to_owned);
    assert_eq!(Some("Wim Writer"), author(&stands).as_deref());
    assert!(Stated::of(&stands).value().get("composer").is_some());
    let (code, errors) = record
        .answered(&letter("M-3", "AU").replace(TIME, ""))
        .await?;
    assert_eq!("AE", code, "{errors:?}");
    let [error] = errors.as_slice() else {
        return Err(format!("{} errors, not one: {errors:?}", errors.len()).into());
    };
    assert!(
        error.contains("|TXA^1^4|101") && !error.contains("context.period"),
        "the field of the message is named: {error}"
    );
    assert_eq!(version, record.letter().await?.0, "it is unchanged");
    record.send("AA", &letter("M-4", "AU")).await?;
    let signed: Value = serde_json::from_str(&record.letter().await?.2)?;
    assert_eq!(Some("Wim Writer"), author(&signed).as_deref());
    assert!(
        Stated::of(&signed).value().get("composer").is_some(),
        "who performed the activity takes no stated author away: {signed}"
    );
    record.serving.stop().await
}

/// Who reads the record as FHIR finds the signed letter, and the dictated one in
/// its history.
#[tokio::test]
async fn a_signed_letter_reads_as_one_final_document_with_its_history() -> Result<(), Box<dyn Error>>
{
    // "Seen today." and "Seen today, no fever.", in base64.
    const DICTATED: &str = "U2VlbiB0b2RheS4=";
    const SIGNED: &str = "U2VlbiB0b2RheSwgbm8gZmV2ZXIu";
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    let signed_text = LETTER.replace("Seen today.", "Seen today, no fever.");
    for message in [
        mdm("M-1", ("DOC-0087", "", "DI"), &[LETTER]),
        mdm("M-2", ("DOC-0087", "", "AU"), &[&signed_text]),
    ] {
        record.send("AA", &message).await?;
    }
    assert_eq!(vec![1], record.held().await?);
    let letter = format!("DocumentReference/{}", record.letter_id("DOC-0087").await?);
    for (path, version, status, text) in [
        (letter.clone(), "2", "final", SIGNED),
        (format!("{letter}/_history/2"), "2", "final", SIGNED),
        (format!("{letter}/_history/1"), "1", "preliminary", DICTATED),
    ] {
        let read = record.read(&path).await?;
        assert_eq!(json!(version), read["meta"]["versionId"], "{read}");
        assert_eq!(json!(status), read["docStatus"], "{read}");
        let parts = read["content"].as_array().ok_or("a content")?;
        assert_eq!(1, parts.len(), "{read}");
        assert_eq!(json!(text), parts[0]["attachment"]["data"], "{read}");
    }
    record.serving.stop().await
}

/// HL7 table 0271 gives the statuses before a signature no order, so the time of
/// the message tells which of two is the later.
#[tokio::test]
async fn before_a_signature_the_newer_letter_holds() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    let at = |time: &str, message: String| message.replace("20261204100000", time);
    let letter = |control, status, text: &str| {
        let text = LETTER.replace("Seen today.", text);
        mdm(control, ("DOC-0087", "", status), &[&text])
    };
    for (message, status, version) in [
        (letter("M-1", "DO", "One."), "DO", "::1"),
        (
            at("20261204095500", letter("M-2", "IP", "Older.")),
            "DO",
            "::1",
        ),
        (
            at("20261204110000", letter("M-3", "IN", "Newer.")),
            "IN",
            "::2",
        ),
        // A signature counts whatever the time of its message.
        (
            at("20261204103000", letter("M-4", "AU", "Signed.")),
            "AU",
            "::3",
        ),
        (
            at("20261204104500", letter("M-5", "DI", "Late.")),
            "AU",
            "::3",
        ),
    ] {
        record.send("AA", &message).await?;
        let (stands, statuses, _) = record.letter().await?;
        assert_eq!(vec![status], statuses, "{message}");
        assert!(stands.ends_with(version), "{stands}: {message}");
    }
    record.serving.stop().await
}

/// Returns what the failures `queue` lists.
pub(super) async fn listed(queue: &Queue) -> Result<Vec<FailureSummary>, Box<dyn Error>> {
    let filter = Filter {
        limit: 50,
        ..Filter::default()
    };
    Ok(queue.page(&filter).await?.failures)
}

/// A corrected vaccination stands in the queue once, however often the list
/// comes, until a person closes it or corrects the record.
#[tokio::test]
async fn a_corrected_vaccination_is_listed_until_a_person_settles_it() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let Some(record) = Record::listing(VACCINATIONS, Some(Arc::clone(&queue))).await? else {
        return Ok(());
    };
    let of_lot = |lot: &str| INFLUENZA.replace("LOT-1", lot);
    let list = |control: &str, lot: &str| {
        vxu(
            control,
            &[("V-1", &[&of_lot(lot)]), ("V-2", &[PNEUMOCOCCAL])],
        )
    };
    let quiet = (String::from("AA"), Vec::new());
    let first = vxu("M-1", &[("V-1", &[INFLUENZA])]);
    assert_eq!(quiet, record.answered(&first).await?);
    for (tries, control) in [(1, "M-2"), (2, "M-3"), (3, "M-4")] {
        let (code, warnings) = record.answered(&list(control, "LOT-9")).await?;
        assert_eq!(("AA", 1), (code.as_str(), warnings.len()), "{warnings:?}");
        assert_eq!(vec![2], record.held().await?);
        let open = listed(&queue).await?;
        let [one] = open.as_slice() else {
            return Err(format!("{} failures, not one", open.len()).into());
        };
        assert_eq!(
            ("vaccination-number-reused", State::NeedsDecision, tries),
            (one.reason_code.as_str(), one.state, one.tries)
        );
    }
    // The person corrects the record.
    record.correct("LOT-1", "LOT-9").await?;
    assert_eq!(quiet, record.answered(&list("M-5", "LOT-9")).await?);
    assert_eq!(State::Resolved, listed(&queue).await?[0].state);
    // The next correction is one the person leaves as it is, and says so.
    let next = list("M-6", "LOT-7");
    assert_eq!(1, record.answered(&next).await?.1.len());
    let open = listed(&queue).await?;
    let open = open
        .iter()
        .find(|one| one.state == State::NeedsDecision)
        .ok_or("the next one is listed")?;
    let targets = queue.targets(&[open.id]).await?;
    let mut tx = queue.begin().await?;
    let decided = Decided {
        decision: Decision::Discard,
        by: String::from("operator-1"),
        reason: String::from("the record is right"),
    };
    failures::decided(
        &mut tx,
        (
            ferrobridge_operator_api::failures::Lane::Hl7v2,
            &targets[0].record_key,
        ),
        &decided,
    )
    .await?;
    tx.commit().await?;
    assert_eq!(quiet, record.answered(&list("M-7", "LOT-7")).await?);
    assert_eq!(vec![2], record.held().await?);
    record.serving.stop().await
}

/// Its sender would take it for given out (#3867).
#[tokio::test]
async fn a_vaccination_that_comes_again_over_an_inactive_one_is_told() -> Result<(), Box<dyn Error>>
{
    let Some(record) = Record::open(VACCINATIONS).await? else {
        return Ok(());
    };
    let sent = |control: &str| vxu(control, &[("V-1", &[INFLUENZA])]);
    let quiet = (String::from("AA"), Vec::new());
    assert_eq!(quiet, record.answered(&sent("M-1")).await?);
    assert_eq!(quiet, record.answered(&sent("M-2")).await?);
    record.stored_as(("LOT-1", "LOT-1"), "800").await?;
    let (code, told) = record.answered(&sent("M-3")).await?;
    assert_eq!("AA", code, "{told:?}");
    let [told] = told.as_slice() else {
        return Err(format!("one warning: {told:?}").into());
    };
    assert!(
        told.contains("RXA^1") && told.contains("marked as no longer valid for use"),
        "{told}"
    );
    assert_eq!(vec![1], record.held().await?);
    record.stored_as(("LOT-1", "LOT-1"), "532").await?;
    assert_eq!(quiet, record.answered(&sent("M-4")).await?);
    record.serving.stop().await
}

/// An observation beside a vaccination stands in the `FEEDER_AUDIT` alone, so a
/// change of it is no less one.
#[tokio::test]
async fn a_changed_observation_beside_a_vaccination_is_told_until_the_record_says_it()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let Some(record) = Record::listing(VACCINATIONS, Some(Arc::clone(&queue))).await? else {
        return Ok(());
    };
    let list = |control: &str, count: u8, reaction: &str| {
        let observation =
            format!("OBX|{count}|TX|A-2^Earlier reaction^L|{count}|{reaction}||||||F");
        vxu(
            control,
            &[
                ("V-1", &[INFLUENZA, &observation]),
                ("V-2", &[PNEUMOCOCCAL]),
            ],
        )
    };
    let kept = |errors: &[String]| errors.iter().any(|error| error.contains("OBX^1|"));
    let (code, errors) = record.answered(&list("M-1", 1, "None")).await?;
    assert_eq!(("AA", true), (code.as_str(), kept(&errors)), "{errors:?}");
    for control in ["M-2", "M-3"] {
        let (code, errors) = record.answered(&list(control, 1, "Fever")).await?;
        assert_eq!("AA", code, "{errors:?}");
        assert!(
            errors.iter().any(|error| error.contains("ORC^1^3")),
            "{errors:?}"
        );
        assert!(!kept(&errors), "it is not in the record: {errors:?}");
        assert_eq!(State::NeedsDecision, listed(&queue).await?[0].state);
    }
    record.correct("None", "Fever").await?;
    // Another list counts its observations from another number.
    let (code, errors) = record.answered(&list("M-4", 2, "Fever")).await?;
    assert_eq!(("AA", true), (code.as_str(), kept(&errors)), "{errors:?}");
    assert_eq!(1, errors.len(), "{errors:?}");
    assert_eq!(State::Resolved, listed(&queue).await?[0].state);
    assert_eq!(vec![2], record.held().await?);
    record.serving.stop().await
}

/// The queue names no patient but the one the message is about.
#[tokio::test]
async fn a_letter_under_the_number_of_another_patient_is_listed() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let Some(record) = Record::listing(DOCUMENTS, Some(Arc::clone(&queue))).await? else {
        return Ok(());
    };
    let letter = |control| mdm(control, ("DOC-0087", "", "AU"), &[LETTER]);
    record.send("AA", &letter("M-1")).await?;
    let (code, warnings) = record
        .answered(&letter("M-2").replace(PATIENT, OTHER))
        .await?;
    assert_eq!("AA", code, "{warnings:?}");
    let [warning] = warnings.as_slice() else {
        return Err(format!("{} warnings, not one: {warnings:?}", warnings.len()).into());
    };
    assert!(warning.contains("TXA^1^12") && !warning.contains(PATIENT));
    assert_eq!(vec![1, 1], record.held().await?);
    let open = listed(&queue).await?;
    let reasons: Vec<&str> = open.iter().map(|one| one.reason_code.as_str()).collect();
    assert_eq!(vec!["document-number-of-another-patient"], reasons);
    assert!(!open[0].reason.contains(PATIENT));
    record.serving.stop().await
}

#[tokio::test]
async fn a_signed_letter_after_a_merge_is_the_next_version_where_the_letter_stands()
-> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    let letter = |control, status, text| mdm(control, ("DOC-0087", "", status), &[text]);
    record.send("AA", &letter("M-1", "DI", LETTER)).await?;
    let (first, ..) = record.letter().await?;
    let merge = crate::support::merged(&record.answering.0, (OTHER, PATIENT)).await;
    for (control, status, version) in [("M-2", "PA", "::2"), ("M-3", "PA", "::2")] {
        let message = letter(control, status, LETTER).replace(PATIENT, OTHER);
        record.send("AA", &message).await?;
        let (stands, ..) = record.letter().await?;
        assert!(stands.ends_with(version), "{control}: {stands}");
        assert_eq!(first.split("::").next(), stands.split("::").next());
    }
    let changed = LETTER.replace("Seen today.", "Seen yesterday.");
    let other_text = letter("M-4", "PA", &changed).replace(PATIENT, OTHER);
    record.send("AE", &other_text).await?;

    drop(merge);
    record.send("AA", &letter("M-5", "AU", LETTER)).await?;
    assert!(record.letter().await?.0.ends_with("::3"));
    record.serving.stop().await
}

#[tokio::test]
async fn a_vaccination_of_a_merged_patient_is_stored_once() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(VACCINATIONS).await? else {
        return Ok(());
    };
    let one = ("V-1", &[INFLUENZA][..]);
    let new = ("V-2", &[PNEUMOCOCCAL][..]);
    record.send("AA", &vxu("M-1", &[one])).await?;
    let _merge = crate::support::merged(&record.answering.0, (OTHER, PATIENT)).await;
    let of_survivor = |control, doses: &[_]| vxu(control, doses).replace(PATIENT, OTHER);
    record.send("AA", &of_survivor("M-2", &[one])).await?;
    assert_eq!(vec![1], record.held().await?);
    record.send("AA", &of_survivor("M-3", &[one, new])).await?;
    assert_eq!(vec![1, 1], record.held().await?);
    record.send("AA", &vxu("M-4", &[one, new])).await?;
    assert_eq!(vec![1, 1], record.held().await?);
    record.serving.stop().await
}
