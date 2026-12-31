// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An allergy that cannot be stored, and one that is said to be none: the visit it
//! came with is stored, and the sender is told (#3406). The face runs over the
//! shipped `hl7v2-allergy` and `hl7v2-visit` sets and a stub CDR. Every message
//! here is invented.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use eehrxf::record::gather;
use ferrobridge_operator_api::failures::{FailureSummary, State};
use ferrobridge_server::facade::programs::Programs;
use ferrobridge_server::facade::{Facade, Settings, programs};
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::hl7v2::Face;
use ferrobridge_server::hl7v2::visit::stored::PROFILE;
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::mappings::shipped::holds::{Fault, Holds};
use ferrobridge_server::mappings::shipped::{Library, Shipped};
use ferrobridge_server::terminology::Translator;
use ferrobridge_testkit::containers;
use ferrobridge_testkit::stubs::its_rest;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers};

use super::super::record::listed;
use super::super::{PATIENT, lane, message, send, stored};
use crate::facade::{EHR_ID, ehr_body};
use crate::hl7v2::{
    CONTAINERS, Echo, Running, Serving, client, handle, mount_echo, settings, terminology_stub,
};

/// The template an allergy is stored on.
pub(super) const SUMMARY: &str = "openEHR-EHR-COMPOSITION.ferrobridge_patient_summary.v1.1.0";

/// The archetype of an allergy.
pub(super) const ALLERGY: &str = "adverse_reaction_risk";

/// An allergy.
pub(super) const PENICILLIN: &str = "AL1|1|DA|7980^Penicillin^RXNORM|SV|Rash";

/// Another one.
pub(super) const PEANUT: &str = "AL1|1|FA|91935009^Allergy to peanut^SCT|MO|Hives";

/// Starts the face over both sets, the template `missing` not in the CDR, and
/// returns it with its terminology server.
pub(super) async fn start(missing: Option<&str>) -> Result<(Running, MockServer), Box<dyn Error>> {
    start_listing(held(missing), None).await
}

/// Returns what holds the template `missing`, which is not in the CDR.
pub(super) fn held(missing: Option<&str>) -> Arc<Holds> {
    let holds = Arc::new(Holds::default());
    if let Some(template) = missing {
        holds.hold(template, Fault::Missing, String::from("not in the CDR"));
    }
    holds
}

/// Starts another replica of `running`: a face over the same CDR and state store, with
/// claims of its own.
pub(super) async fn replica(running: &Running) -> Result<(Serving, MockServer), Box<dyn Error>> {
    let cdr = &running.cdr;
    let compiled = compiled(cdr, held(None)).await?;
    let (names, term) = terminology_stub().await;
    let of_one = &running.facade;
    let facade = Facade::new(
        compiled,
        of_one.store_handle(),
        client(cdr),
        of_one.settings().clone(),
    );
    let facade = Arc::new(facade.with_translator(Translator::new(Some(term))));
    let mut lane = lane();
    lane.source()["profiles"]["Encounter"] = json!(PROFILE);
    let routes = lane.routes()?;
    let wiring = (lane.listeners, routes, lane.inbox, lane.failures);
    Ok((Serving::start_routed(facade, wiring, None).await?, names))
}

/// Compiles both sets against the templates of `cdr`, without those `holds` holds.
async fn compiled(cdr: &MockServer, holds: Arc<Holds>) -> Result<Programs, Box<dyn Error>> {
    let shipped = ["hl7v2-allergy", "hl7v2-visit"]
        .map(|name| Shipped::named(name).ok_or("the set is shipped"))
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    let sets = programs::read_sets(&shipped, None)?;
    let library = Library::of(&sets)?;
    let templates = programs::fetch_templates(&sets, &client(cdr), Some(&library)).await?;
    Ok(programs::compile_sets(&sets, &templates)?.with_holds(holds))
}

/// Starts the same without the templates that `holds` holds, and with the failures
/// `queue`.
pub(super) async fn start_listing(
    holds: Arc<Holds>,
    queue: Option<Arc<Queue>>,
) -> Result<(Running, MockServer), Box<dyn Error>> {
    let settings = (settings(), Echo::Sent);
    start_as(holds, (queue, settings), |face| face).await
}

/// Starts the face over both sets whose messages wait for no other one, with the
/// failures `queue`.
pub(super) async fn start_at_once(
    queue: Option<Arc<Queue>>,
) -> Result<(Running, MockServer), Box<dyn Error>> {
    start_losing(0, queue).await
}

/// Starts the same over a CDR that loses the answers of the first `lost` contributions.
pub(super) async fn start_losing(
    lost: usize,
    queue: Option<Arc<Queue>>,
) -> Result<(Running, MockServer), Box<dyn Error>> {
    start_with(settings(), lost, queue).await
}

/// Starts the same over a CDR that makes the record of a patient who has none.
pub(super) async fn start_creating(
    queue: Option<Arc<Queue>>,
) -> Result<(Running, MockServer), Box<dyn Error>> {
    let settings = Settings {
        ehr_policy: Policy::CreateOnFirstWrite,
        ..settings()
    };
    start_with(settings, 0, queue).await
}

/// Starts the face with `settings` over a CDR that loses the first `lost` answers.
async fn start_with(
    settings: Settings,
    lost: usize,
    queue: Option<Arc<Queue>>,
) -> Result<(Running, MockServer), Box<dyn Error>> {
    let settings = (settings, Echo::Losing(lost));
    start_as(held(None), (queue, settings), |face| {
        face.with_order_wait(Duration::ZERO)
    })
    .await
}

/// Starts the same as [`start_listing`], as `made` makes the face.
async fn start_as(
    holds: Arc<Holds>,
    (queue, (settings, echo)): (Option<Arc<Queue>>, (Settings, Echo)),
    made: impl FnOnce(Face) -> Face,
) -> Result<(Running, MockServer), Box<dyn Error>> {
    let cdr = MockServer::start().await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .respond_with(ResponseTemplate::new(200).set_body_string(ehr_body()))
        .mount(&cdr)
        .await;
    mount_echo(&cdr, CONTAINERS, echo).await;
    let compiled = compiled(&cdr, holds).await?;
    let (names, term) = terminology_stub().await;
    let store = Arc::new(MemoryStore::default());
    let identity = crate::support::served_identity(&cdr, settings).await;
    let facade = Facade::new(compiled, handle(&store), client(&cdr), identity);
    let facade = Arc::new(facade.with_translator(Translator::new(Some(term))));
    let mut lane = lane();
    lane.failures = queue;
    lane.source()["profiles"]["Encounter"] = json!(PROFILE);
    let routes = lane.routes()?;
    let wiring = (lane.listeners, routes, lane.inbox, lane.failures);
    let serving = Serving::start_as(Arc::clone(&facade), wiring, None, made).await?;
    let running = Running {
        cdr,
        facade,
        state: store,
        serving,
    };
    Ok((running, names))
}

/// Has the CDR of `running` answer `status` to each contribution that holds `what`.
pub(super) async fn refuse(running: &Running, status: u16, what: &str) {
    let what = what.to_owned();
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/contribution")))
        .and(move |request: &Request| String::from_utf8_lossy(&request.body).contains(&what))
        .respond_with(ResponseTemplate::new(status))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
}

/// Returns an admission with `allergies`.
pub(super) fn admission(control: &str, allergies: &[&str]) -> String {
    let visit = format!(
        "PV1|1|I|WARD-1^ROOM-1^BED-1{}VISIT-1{}202612040845+0100",
        "|".repeat(16),
        "|".repeat(25)
    );
    let mut body = vec!["EVN||20261204100000+0100", visit.as_str()];
    body.extend(allergies);
    message(("ADT^A01^ADT_A01", control, PATIENT), &body)
}

/// Returns the last contribution of `running` as it was sent.
pub(super) async fn last(running: &Running) -> Result<Value, Box<dyn Error>> {
    let path = format!("/ehr/{EHR_ID}/contribution");
    let sent = running.requests("POST", &path).await;
    Ok(serde_json::from_slice(
        sent.last().ok_or("a contribution")?,
    )?)
}

#[tokio::test]
async fn an_allergy_without_its_template_leaves_the_visit_stored() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start(Some(SUMMARY)).await?;
    let (code, errors) = send(&running, &admission("M-1", &[PENICILLIN])).await?;
    assert_eq!("AE", code, "{errors:?}");
    assert!(
        (errors.iter()).any(|one| one.contains("AL1^1^3") && one.contains("same message again")),
        "{errors:?}"
    );
    assert_eq!(vec![1], stored(&running).await?, "the visit");
    assert!(!last(&running).await?.to_string().contains(ALLERGY));
    running.stop().await
}

#[tokio::test]
async fn an_allergy_the_cdr_refuses_leaves_the_visit_stored() -> Result<(), Box<dyn Error>> {
    for status in [400, 422] {
        let (running, _names) = start(None).await?;
        refuse(&running, status, ALLERGY).await;
        let (code, errors) = send(&running, &admission("M-1", &[PENICILLIN])).await?;
        assert_eq!("AE", code, "{errors:?}");
        assert!(
            (errors.iter()).any(|one| one.contains("the CDR refuses its content")),
            "{errors:?}"
        );
        assert_eq!(
            vec![2, 1],
            stored(&running).await?,
            "the visit goes once more, alone"
        );
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_fault_that_is_not_the_allergys_is_answered_as_before() -> Result<(), Box<dyn Error>> {
    for (status, answer, tries) in [(422, "AE", vec![2, 1]), (503, "AR", vec![2])] {
        let (running, _names) = start(None).await?;
        refuse(&running, status, "").await;
        let (code, errors) = send(&running, &admission("M-1", &[PENICILLIN])).await?;
        assert_eq!(answer, code, "{status}: {errors:?}");
        let mut sent = stored(&running).await?;
        sent.dedup();
        assert_eq!(tries, sent, "{status}");
        running.stop().await?;
    }
    Ok(())
}

/// The registry of the stub settles RXNORM and SCT, and no other name.
#[tokio::test]
async fn a_code_the_terminology_server_does_not_know_is_told_and_not_stored()
-> Result<(), Box<dyn Error>> {
    for (allergen, is_stored) in [
        ("NKDA^No Known Drug Allergies^ALG", false),
        ("NKDA^No Known Drug Allergies^RXNORM", false),
        ("NKDA^No Known Drug Allergies^FDDC", false),
        ("NKDA^Geen bekende allergieen^NORTHSITE", false),
        ("^NKDA", false),
        ("716186003^No known allergy^SCT", false),
        ("NKA^None^L^716186003^No known allergy^SCT", false),
        // It contradicts itself, and a severity or a reaction makes it no allergy.
        ("716186003^No known allergy^SCT|SV|Rash", false),
        ("NKA^None^L^716186003^No known allergy^SCT|SV|Rash", false),
        ("91935009^Allergy to peanut^SCT", true),
        ("7980^Penicillin^RXNORM", true),
    ] {
        let (running, _names) = start(None).await?;
        let list = format!("AL1|1|DA|{allergen}");
        let (code, errors) = send(&running, &admission("M-1", &[&list])).await?;
        assert_eq!("AA", code, "{allergen}: {errors:?}");
        let is_told =
            (errors.iter()).any(|one| one.contains("AL1^1^3") && one.contains("not stored"));
        assert_eq!(!is_stored, is_told, "{allergen}: {errors:?}");
        let expected = if is_stored { 2 } else { 1 };
        assert_eq!(vec![expected], stored(&running).await?, "{allergen}");
        running.stop().await?;
    }
    Ok(())
}

/// The summary quotes an allergy whose status no code of FHIR says (R4 `ait-1`).
#[tokio::test]
async fn the_summary_says_the_doubt_and_the_reaction_of_a_suspected_allergy()
-> Result<(), Box<dyn Error>> {
    let (running, _names) = start(None).await?;
    let suspect = "IAM|1|DA|7980^Penicillin^RXNORM|SV|Rash|A|77||||||||||S";
    let body = ["EVN||20261204100000+0100", "PV1|1|N", suspect];
    let message = message(("ADT^A60^ADT_A60", "M-1", PATIENT), &body);
    let (code, errors) = send(&running, &message).await?;
    assert_eq!("AA", code, "{errors:?}");
    let sent = last(&running).await?;
    let gathered = gather(&[sent["versions"][0]["data"].clone()]);
    let [quoted] = gathered.quoted.as_slice() else {
        return Err(format!("{} quoted: {sent}", gathered.quoted.len()).into());
    };
    let line = quoted.line();
    for said in ["Penicillin", "S, suspect", "SV, Severe", "Rash"] {
        assert!(line.contains(said), "{said}: {line}");
    }
    running.stop().await
}

/// What a terminology server that is down would say of a code is not known, so the
/// sender sends the message again (HL7 v2.5.1 §2.9.2.2).
#[tokio::test]
async fn a_terminology_server_that_does_not_answer_is_no_unknown_code() -> Result<(), Box<dyn Error>>
{
    let (running, names) = start(None).await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/r4/CodeSystem/$lookup"))
        .respond_with(ResponseTemplate::new(503))
        .with_priority(1)
        .mount(&names)
        .await;
    let bare = admission("M-1", &["AL1|1|DA|7980^Penicillin^RXNORM"]);
    let (code, errors) = send(&running, &bare).await?;
    assert_eq!("AR", code, "{errors:?}");
    assert!(
        (errors.iter()).any(|one| one.contains("cannot translate codes")),
        "{errors:?}"
    );
    assert!(stored(&running).await?.is_empty(), "nothing is stored");
    running.stop().await
}

/// A server that refuses the question did answer, and it does not say that it knows
/// the code, so a person looks at the allergy and the visit is not held up.
#[tokio::test]
async fn a_terminology_server_that_refuses_the_question_does_not_know_the_code()
-> Result<(), Box<dyn Error>> {
    let outcome = json!({
        "resourceType": "OperationOutcome",
        "issue": [{"severity": "error", "code": "processing", "diagnostics": "no such code"}]
    });
    for (status, answer, visits) in [
        (400, "AA", vec![1]),
        (404, "AA", vec![1]),
        (422, "AA", vec![1]),
        (401, "AR", vec![]),
        (403, "AR", vec![]),
        (408, "AR", vec![]),
        (429, "AR", vec![]),
    ] {
        let (running, names) = start(None).await?;
        Mock::given(matchers::method("POST"))
            .and(matchers::path("/r4/CodeSystem/$lookup"))
            .and(matchers::body_string_contains("NKDA"))
            .respond_with(ResponseTemplate::new(status).set_body_json(&outcome))
            .with_priority(1)
            .mount(&names)
            .await;
        let bare = admission("M-1", &["AL1|1|DA|NKDA^No Known Drug Allergies^RXNORM"]);
        let (code, errors) = send(&running, &bare).await?;
        assert_eq!(answer, code, "{status}: {errors:?}");
        let is_told =
            (errors.iter()).any(|one| one.contains("AL1^1^3") && one.contains("not stored"));
        assert_eq!(answer == "AA", is_told, "{status}: {errors:?}");
        assert_eq!(visits, stored(&running).await?, "{status}: the visit alone");
        running.stop().await?;
    }
    Ok(())
}

/// IAM-17 `E` counts beside an AL1, which `ADT_A01` has no IAM for, and beside an IAM.
#[tokio::test]
async fn an_allergy_the_same_message_calls_erroneous_is_not_stored() -> Result<(), Box<dyn Error>> {
    let erroneous = "IAM|1|DA|7980^Penicillin^RXNORM|||A|77||||||||||E";
    let stated = "IAM|2|DA|7980^Penicillin^RXNORM|SV|Rash|A";
    let change = |allergies: &[&str]| {
        let body = [&["EVN||20261204100000+0100", "PV1|1|N"][..], allergies].concat();
        message(("ADT^A60^ADT_A60", "M-1", PATIENT), &body)
    };
    for (message, place, expected) in [
        (admission("M-1", &[PENICILLIN, erroneous]), "AL1^1^3", 1),
        (change(&[erroneous, stated]), "IAM^2^3", 0),
        // Another number is another allergy.
        (change(&[erroneous, &format!("{stated}|78")]), "", 1),
    ] {
        let (running, _names) = start(None).await?;
        let (code, errors) = send(&running, &message).await?;
        assert_eq!("AA", code, "{errors:?}");
        let is_told =
            |one: &String| one.contains(place) && one.contains("calls this allergy erroneous");
        assert!(errors.iter().any(is_told), "{place}: {errors:?}");
        let sent = stored(&running).await?;
        assert_eq!(expected, sent.iter().sum::<usize>(), "{place}: {sent:?}");
        if place.starts_with("AL1") {
            assert!(!last(&running).await?.to_string().contains(ALLERGY));
        }
        running.stop().await?;
    }
    Ok(())
}

/// The first delivery stored the visit alone, and the same message brings the allergy.
#[tokio::test]
async fn a_message_sent_again_once_the_template_came_stores_its_allergy()
-> Result<(), Box<dyn Error>> {
    let holds = held(Some(SUMMARY));
    let (running, _names) = start_listing(Arc::clone(&holds), None).await?;
    let first = admission("M-1", &[PENICILLIN]);
    assert_eq!("AE", send(&running, &first).await?.0);
    holds.release(SUMMARY);

    let (code, errors) = send(&running, &first).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(
        vec![1, 1],
        stored(&running).await?,
        "the visit, then the allergy"
    );
    assert!(last(&running).await?.to_string().contains(ALLERGY));

    let (code, errors) = send(&running, &admission("M-1", &[PEANUT])).await?;
    assert_eq!("AE", code, "{errors:?}");
    assert!(
        (errors.iter()).any(|one| one.contains("differs")),
        "another message under the number: {errors:?}"
    );
    running.stop().await
}

/// An entry says which sender to ask, and closes when a later message is stored.
#[tokio::test]
async fn the_queue_names_the_sender_and_closes_what_is_stored_since() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    for (missing, reason_code) in [
        (Some(SUMMARY), "allergy-without-template"),
        (None, "allergy-refused"),
    ] {
        let queue = Arc::new(Queue::new(store.pool().clone()));
        let holds = held(missing);
        let (running, _names) = start_listing(Arc::clone(&holds), Some(Arc::clone(&queue))).await?;
        // The CDR refuses this reaction alone.
        refuse(&running, 422, "Hives").await;
        let hives = PENICILLIN.replace("Rash", "Hives");
        for control in ["M-1", "M-2"] {
            let (code, errors) = send(&running, &admission(control, &[&hives])).await?;
            assert_eq!("AE", code, "{errors:?}");
        }
        let one = entry(&queue, reason_code).await?;
        assert_eq!((State::NeedsDecision, 2), (one.state, one.tries));
        assert_eq!("M-2", one.record);
        let named = "LAB^NORTHLAB: AL1-2, AL1-3, AL1-4, AL1-5: ";
        assert!(one.reason.starts_with(named), "{}", one.reason);

        holds.release(SUMMARY);
        let (code, errors) = send(&running, &admission("M-3", &[PENICILLIN])).await?;
        assert_eq!("AA", code, "{errors:?}");
        let one = entry(&queue, reason_code).await?;
        assert_eq!(State::Resolved, one.state, "{reason_code}");
        running.stop().await?;
    }
    Ok(())
}

/// Returns the one entry of `queue` with `reason_code`.
pub(super) async fn entry(
    queue: &Queue,
    reason_code: &str,
) -> Result<FailureSummary, Box<dyn Error>> {
    let mut found = listed(queue).await?;
    found.retain(|one| one.reason_code == reason_code);
    let count = found.len();
    let one = found.pop().filter(|_| count == 1);
    one.ok_or_else(|| format!("{count} entries of {reason_code}, not one").into())
}

#[tokio::test]
async fn a_code_for_none_known_beside_a_reaction_goes_to_a_person() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let (running, _names) = start_listing(held(None), Some(Arc::clone(&queue))).await?;
    let none = "AL1|1|DA|716186003^No known allergy^SCT|SV|Rash";
    let (code, errors) = send(&running, &admission("M-1", &[none])).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert!(!last(&running).await?.to_string().contains(ALLERGY));
    let one = entry(&queue, "allergy-not-taken").await?;
    assert_eq!(State::NeedsDecision, one.state);
    running.stop().await
}

/// `AL1|1|DA|NKDA^No Known Drug Allergies^L|SV|Rash` contradicts itself, and nothing but a
/// list of words would tell it from `PEN^Penicillin^L|SV|Rash` (#3509).
#[tokio::test]
async fn an_allergy_stored_in_words_is_told_to_its_sender() -> Result<(), Box<dyn Error>> {
    for (allergen, is_asked) in [
        ("NKDA^No Known Drug Allergies^L", true),
        ("NKDA^No Known Drug Allergies^RXNORM", true),
        ("^No known allergies", true),
        ("PEN^Penicillin^L", true),
        ("7980^Penicillin^RXNORM", false),
        ("PEN^Penicillin^L^7980^Penicillin^RXNORM", false),
    ] {
        let (running, _names) = start(None).await?;
        let list = format!("AL1|1|DA|{allergen}|SV|Rash");
        let (code, errors) = send(&running, &admission("M-1", &[&list])).await?;
        assert_eq!("AA", code, "{allergen}: {errors:?}");
        assert_eq!(vec![2], stored(&running).await?, "{allergen} is stored");
        assert!(last(&running).await?.to_string().contains("Rash"));
        let is_told = |errors: &[String]| {
            (errors.iter()).any(|one| {
                one.contains("AL1^1^3") && one.contains("look whether it names an allergen")
            })
        };
        assert_eq!(is_asked, is_told(&errors), "{allergen}: {errors:?}");
        // It stands, so the next list that holds it asks nothing.
        let (code, errors) = send(&running, &admission("M-2", &[&list])).await?;
        assert_eq!("AA", code, "{allergen}: {errors:?}");
        assert!(!is_told(&errors), "{allergen}: {errors:?}");
        running.stop().await?;
    }
    Ok(())
}

/// A server that does not answer keeps no allergy with a severity out, and says no more
/// than one that does not know the code.
#[tokio::test]
async fn an_allergy_with_a_severity_waits_for_no_terminology_server() -> Result<(), Box<dyn Error>>
{
    let (running, names) = start(None).await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/r4/CodeSystem/$lookup"))
        .and(matchers::body_string_contains("7980"))
        .respond_with(ResponseTemplate::new(503))
        .with_priority(1)
        .mount(&names)
        .await;
    let (code, errors) = send(&running, &admission("M-1", &[PENICILLIN])).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(vec![2], stored(&running).await?);
    assert!(
        (errors.iter()).any(|one| one.contains("look whether it names an allergen")),
        "{errors:?}"
    );
    running.stop().await
}

#[tokio::test]
async fn an_allergy_stored_in_words_is_listed_once_for_a_person() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let (running, _names) = start_listing(held(None), Some(Arc::clone(&queue))).await?;
    let none = "AL1|1|DA|NKDA^No Known Drug Allergies^L|SV|Rash";
    for control in ["M-1", "M-2"] {
        let (code, errors) = send(&running, &admission(control, &[none])).await?;
        assert_eq!("AA", code, "{errors:?}");
    }
    let one = entry(&queue, "allergy-stored-in-words").await?;
    assert_eq!((State::NeedsDecision, 1), (one.state, one.tries));
    assert_eq!("M-1", one.record);
    let whole = queue.one(one.id).await?.ok_or("it is there")?;
    assert_eq!(None, whole.composition);
    let named = "LAB^NORTHLAB: AL1-2, AL1-3, AL1-4, AL1-5: ";
    assert!(one.reason.starts_with(named), "{}", one.reason);
    assert!(!one.reason.contains("NKDA"), "a value: {}", one.reason);
    let open = "the next patient with these words opens the entry again";
    assert!(one.reason.contains(open), "{}", one.reason);
    // Another reaction is another version of the allergy, and the same words.
    let changed = none.replace("Rash", "Hives");
    let (code, errors) = send(&running, &admission("M-3", &[&changed])).await?;
    assert_eq!("AA", code, "{errors:?}");
    let one = entry(&queue, "allergy-stored-in-words").await?;
    assert_eq!((State::NeedsDecision, 2), (one.state, one.tries));
    running.stop().await
}

/// Words that a person dismissed are asked about again beside a real allergy (#3600). The
/// entry is of the allergy as it stands, so of one patient.
#[tokio::test]
async fn dismissed_words_are_asked_about_beside_a_real_allergy() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let (running, _names) = start_listing(held(None), Some(Arc::clone(&queue))).await?;
    let none = "AL1|1|DA|NKDA^No Known Drug Allergies^L|SV|Rash";
    let (code, errors) = send(&running, &admission("M-1", &[none])).await?;
    assert_eq!("AA", code, "{errors:?}");
    let beside = "allergy-in-words-beside-another";
    let codes = |listed: Vec<FailureSummary>| -> Vec<String> {
        listed.into_iter().map(|one| one.reason_code).collect()
    };
    assert_eq!(
        vec![String::from("allergy-stored-in-words")],
        codes(listed(&queue).await?),
        "nothing else stands"
    );
    // A person settles the words, and the real one comes later.
    let dismissed = sqlx::query("UPDATE failure SET state = 'dismissed'");
    dismissed.execute(store.pool()).await?;
    let real = PENICILLIN.replace("AL1|1", "AL1|2");
    let (code, errors) = send(&running, &admission("M-2", &[none, &real])).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert!(
        !(errors.iter()).any(|one| one.contains("AL1^2^3")),
        "the penicillin has a good code: {errors:?}"
    );
    let one = entry(&queue, beside).await?;
    assert_eq!(State::NeedsDecision, one.state);
    for value in ["NKDA", "No Known", "Penicillin", "7980"] {
        assert!(!one.reason.contains(value), "a value: {}", one.reason);
    }
    // The same list once more asks nothing new.
    let (code, errors) = send(&running, &admission("M-3", &[none, &real])).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(1, entry(&queue, beside).await?.tries);
    let words = entry(&queue, "allergy-stored-in-words").await?;
    assert_eq!(State::Dismissed, words.state);
    running.stop().await
}

/// Two local codes that a person looked at, and then NKDA in words beside them.
#[tokio::test]
async fn each_allergy_in_words_has_its_entry_and_one_more_opens_its_own_alone()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let (running, _names) = start_listing(held(None), Some(Arc::clone(&queue))).await?;
    let local = [
        "AL1|1|DA|LOC-1^Synthetic one^L|SV|Rash",
        "AL1|2|DA|LOC-2^Synthetic two^L|SV|Rash",
    ];
    let states = async || -> Result<Vec<State>, Box<dyn Error>> {
        let mut all = listed(&queue).await?;
        all.sort_by_key(|one| one.id);
        let asked = all.into_iter();
        let asked = asked.filter(|one| one.reason_code == "allergy-in-words-beside-another");
        Ok(asked.map(|one| one.state).collect())
    };
    let (code, errors) = send(&running, &admission("M-1", &local)).await?;
    assert_eq!("AA", code, "{errors:?}");
    for place in ["AL1^1^3", "AL1^2^3"] {
        assert!(errors.iter().any(|one| one.contains(place)), "{errors:?}");
    }
    assert_eq!(vec![State::NeedsDecision; 2], states().await?);
    sqlx::query("UPDATE failure SET state = 'dismissed'")
        .execute(store.pool())
        .await?;
    let none = "AL1|3|DA|NKDA^No Known Drug Allergies^L|SV|Rash";
    let more = [local[0], local[1], none];
    let (code, errors) = send(&running, &admission("M-2", &more)).await?;
    assert_eq!("AA", code, "{errors:?}");
    let (settled, open) = (State::Dismissed, State::NeedsDecision);
    assert_eq!(vec![settled, settled, open], states().await?);
    // The next one leaves the entry that is still open, since nobody answered it.
    let last = "AL1|4|DA|LOC-3^Synthetic three^L|SV|Rash";
    let more = [local[0], local[1], none, last];
    let (code, errors) = send(&running, &admission("M-3", &more)).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(vec![settled, settled, open, open], states().await?);
    running.stop().await
}

/// Somebody writes the allergy between the reading of it and the commit.
#[tokio::test]
async fn a_change_the_cdr_refuses_leaves_the_rest_stored() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start(None).await?;
    let (code, errors) = send(&running, &admission("M-1", &[PENICILLIN])).await?;
    assert_eq!("AA", code, "{errors:?}");
    // The other allergy has hives too, so the changed one is known by its code.
    refuse(&running, 409, "7980").await;
    // A CDR that refused a contribution does not hold it.
    Mock::given(matchers::method("GET"))
        .and(matchers::path_regex(format!(
            "^/ehr/{EHR_ID}/contribution/[^/]+$"
        )))
        .respond_with(its_rest::not_found("no such contribution"))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    let hives = PENICILLIN.replace("Rash", "Hives");
    let (code, errors) = send(&running, &admission("M-2", &[&hives, PEANUT])).await?;
    assert_eq!("AE", code, "{errors:?}");
    assert!(
        (errors.iter()).any(|one| one.contains("AL1^1^3")
            && one.contains("the change was refused")
            && one.contains("may be out of date")),
        "{errors:?}"
    );
    let stored = last(&running).await?.to_string();
    assert!(
        stored.contains("91935009") && !stored.contains("7980"),
        "{stored}"
    );
    running.stop().await
}

/// Somebody writes the allergy after it was held against the message and before the commit.
#[tokio::test]
async fn an_allergy_changed_after_it_was_judged_is_not_replaced() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start(None).await?;
    let (code, errors) = send(&running, &admission("M-1", &[PENICILLIN])).await?;
    assert_eq!("AA", code, "{errors:?}");
    let first = last(&running).await?;
    let mut versions = first["versions"].as_array().ok_or("versions")?.iter();
    let is_allergy = |one: &Value| one["data"].to_string().contains(ALLERGY);
    let place = versions.position(is_allergy).ok_or("the allergy")?;
    let container = CONTAINERS.get(place).ok_or("a container")?;
    let version = its_rest::version_body(
        &format!("{container}::ferrobridge.test::2"),
        "532",
        "2026-12-04T10:00:00Z",
        Some(&first["versions"][place]["data"]),
    );
    let reads = Arc::new(AtomicUsize::new(0));
    // The first read holds the one of the bridge.
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/versioned_composition/{container}/version"
        )))
        .and(move |_: &Request| reads.fetch_add(1, Ordering::SeqCst) > 0)
        .respond_with(its_rest::retrieved(&version))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    // The CDR refuses what follows a version that is no longer the latest.
    let superseded = format!("{container}::ferrobridge.test::1");
    refuse(&running, 412, &superseded).await;
    let hives = PENICILLIN.replace("Rash", "Hives");
    let (code, errors) = send(&running, &admission("M-2", &[&hives, PEANUT])).await?;
    assert_eq!("AE", code, "{errors:?}");
    assert!(
        (errors.iter()).any(|one| one.contains("AL1^1^3") && one.contains("somebody else")),
        "{errors:?}"
    );
    let stored = last(&running).await?.to_string();
    assert!(
        stored.contains("91935009") && !stored.contains("7980"),
        "{stored}"
    );

    // What somebody wrote by hand stands, and the queue keeps the question.
    let before = super::super::stored(&running).await?;
    let (code, errors) = send(&running, &admission("M-2", &[&hives, PEANUT])).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert!(
        (errors.iter()).any(|one| one.contains("changed or removed in the record")),
        "{errors:?}"
    );
    assert_eq!(before, super::super::stored(&running).await?);
    running.stop().await
}

/// Each deletion is a CONTRIBUTION of its own, and somebody writes the second allergy
/// while the first is deleted.
#[tokio::test]
async fn after_the_first_deletion_nobody_is_told_that_nothing_is_withdrawn()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let (running, _names) = start_listing(held(None), Some(Arc::clone(&queue))).await?;
    let change = |control: &str, allergies: &[&str]| {
        let body = [&["EVN||20261204100000+0100", "PV1|1|N"][..], allergies].concat();
        message(("ADT^A60^ADT_A60", control, PATIENT), &body)
    };
    let both = [
        "IAM|1|DA|7980^Penicillin^RXNORM|SV|Rash|A|77",
        "IAM|2|FA|91935009^Allergy to peanut^SCT|MO|Hives|A|78",
    ];
    let (code, errors) = send(&running, &change("M-1", &both)).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(vec![2], stored(&running).await?);

    let second = CONTAINERS.get(1).ok_or("a container")?;
    let written = last(&running).await?["versions"][1]["data"].clone();
    let version = its_rest::version_body(
        &format!("{second}::ferrobridge.test::2"),
        "532",
        "2026-12-04T10:00:00Z",
        Some(&written),
    );
    let is_deleted = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&is_deleted);
    // It watches the deletion (`523`, openEHR version lifecycle state) and answers nothing.
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/contribution")))
        .and(move |request: &Request| {
            let is_deletion = String::from_utf8_lossy(&request.body).contains("\"523\"");
            seen.fetch_or(is_deletion, Ordering::SeqCst);
            false
        })
        .respond_with(ResponseTemplate::new(500))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/versioned_composition/{second}/version"
        )))
        .and(move |_: &Request| is_deleted.load(Ordering::SeqCst))
        .respond_with(its_rest::retrieved(&version))
        .with_priority(1)
        .mount(&running.cdr)
        .await;

    let gone = ["IAM|1|||||D|77", "IAM|2|||||D|78"];
    let (code, errors) = send(&running, &change("M-2", &gone)).await?;
    assert_eq!("AE", code, "{errors:?}");
    let one = entry(&queue, "withdrawal-changed-since").await?;
    assert!(
        one.reason.contains("may be withdrawn already")
            && !one.reason.contains("nothing is withdrawn"),
        "{}",
        one.reason
    );

    let (code, errors) = send(&running, &change("M-2", &gone)).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert!(
        (errors.iter()).any(|one| one.contains("IAM^2") && one.contains("changed or removed")),
        "{errors:?}"
    );
    assert_eq!(vec![2, 1], stored(&running).await?, "one deletion");
    running.stop().await
}
