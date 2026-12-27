// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An allergy that cannot be stored, and one that is said to be none: the visit it
//! came with is stored, and the sender is told (#3406). The face runs over the
//! shipped `hl7v2-allergy` and `hl7v2-visit` sets and a stub CDR. Every message
//! here is invented.

use std::error::Error;
use std::sync::Arc;

use eehrxf::record::gather;
use ferrobridge_server::facade::{Facade, programs};
use ferrobridge_server::hl7v2::visit::stored::PROFILE;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::mappings::shipped::holds::{Fault, Holds};
use ferrobridge_server::mappings::shipped::{Library, Shipped};
use ferrobridge_server::terminology::Translator;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers};

use super::super::{PATIENT, lane, message, send, stored};
use crate::facade::{EHR_ID, ehr_body};
use crate::hl7v2::{
    CONTAINERS, Echo, Running, Serving, client, handle, mount_echo, settings, terminology_stub,
};

/// The template an allergy is stored on.
const SUMMARY: &str = "ferrobridge_patient_summary.v1.1.0";

/// The archetype of an allergy.
const ALLERGY: &str = "adverse_reaction_risk";

/// An allergy.
const PENICILLIN: &str = "AL1|1|DA|7980^Penicillin^RXNORM|SV|Rash";

/// Starts the face over both sets, the template `missing` not in the CDR, and
/// returns it with its terminology server.
async fn start(missing: Option<&str>) -> Result<(Running, MockServer), Box<dyn Error>> {
    let cdr = MockServer::start().await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .respond_with(ResponseTemplate::new(200).set_body_string(ehr_body()))
        .mount(&cdr)
        .await;
    mount_echo(&cdr, CONTAINERS, Echo::Sent).await;
    let shipped = ["hl7v2-allergy", "hl7v2-visit"]
        .map(|name| Shipped::named(name).ok_or("the set is shipped"))
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    let sets = programs::read_sets(&shipped, None)?;
    let library = Library::of(&sets)?;
    let templates = programs::fetch_templates(&sets, &client(&cdr), Some(&library)).await?;
    let holds = Arc::new(Holds::default());
    if let Some(template) = missing {
        holds.hold(template, Fault::Missing, String::from("not in the CDR"));
    }
    let compiled = programs::compile_sets(&sets, &templates)?.with_holds(holds);
    let (names, term) = terminology_stub().await;
    let store = Arc::new(MemoryStore::default());
    let identity = crate::support::served_identity(&cdr, settings()).await;
    let facade = Facade::new(compiled, handle(&store), client(&cdr), identity);
    let facade = Arc::new(facade.with_translator(Translator::new(Some(term))));
    let mut lane = lane();
    lane.source()["profiles"]["Encounter"] = json!(PROFILE);
    let routes = lane.routes()?;
    let wiring = (lane.listeners, routes, lane.inbox, lane.failures);
    let serving = Serving::start_routed(Arc::clone(&facade), wiring, None).await?;
    let running = Running {
        cdr,
        facade,
        serving,
    };
    Ok((running, names))
}

/// Has the CDR of `running` answer `status` to each contribution that holds `what`.
async fn refuse(running: &Running, status: u16, what: &'static str) {
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/contribution")))
        .and(move |request: &Request| String::from_utf8_lossy(&request.body).contains(what))
        .respond_with(ResponseTemplate::new(status))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
}

/// Returns an admission with `allergies`.
fn admission(control: &str, allergies: &[&str]) -> String {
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
async fn last(running: &Running) -> Result<Value, Box<dyn Error>> {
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
    assert_eq!("AA", code, "{errors:?}");
    assert!(
        (errors.iter()).any(|one| one.contains("AL1^1^3") && one.contains("in a new message")),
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
        assert_eq!("AA", code, "{errors:?}");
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

/// `ALG` and the name of a site are no coding systems of HL7 table 0396.
#[tokio::test]
async fn a_code_no_published_system_holds_is_told_and_not_stored() -> Result<(), Box<dyn Error>> {
    for (allergen, is_stored) in [
        ("NKDA^No Known Drug Allergies^ALG", false),
        ("NKDA^Geen bekende allergieen^NORTHSITE", false),
        ("^NKDA", false),
        ("716186003^No known allergy^SCT", false),
        ("NKA^None^L^716186003^No known allergy^SCT", false),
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
