// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! ADT messages through the face into the reference CDR, with the shipped
//! visit mapping and template: one composition per visit number, a version of
//! it for each message that changes the visit, and its deletion for A11
//! (HL7 v2.4 chapter 3, #3086). The cases run only when `FERROBRIDGE_E2E=1`
//! admits the harness. Every person, number and place is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::hl7v2::Acknowledgment;
use ferrobridge_operator_api::sources::{Kind, Write};
use ferrobridge_operator_api::trial::{Tried, Visit};
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::{Facade, Settings, programs};
use ferrobridge_server::hl7v2::visit::encounter::DEATH;
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::placed::{self, Issuer, Key};
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::identity::visit::VisitRecord;
use ferrobridge_server::inbound::store::InboxStore;
use ferrobridge_server::sources::{Routes, Source};
use ferrobridge_server::terminology::Translator;
use ferrobridge_testkit::containers;
use serde_json::{Value, json};

use super::{Serving, face_settings, segments};

/// The shipped mapping.
const MAPPING: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/hl7v2-visit"
);

/// The shipped template.
const TEMPLATE: &str =
    include_str!("../../../../../crates/eehrxf/templates/hl7v2-visit/ferrobridge_visit.opt");

/// The face over a CDR of its own.
struct Hospital {
    /// The CDR, held so it keeps running.
    cdr: containers::Cdr,
    /// The state store and its secrets, held so they stay.
    _state: Box<dyn std::any::Any + Send>,
    /// The identity source and the terminology server, held so they keep answering.
    _answering: (wiremock::MockServer, wiremock::MockServer),
    /// The face.
    serving: Serving,
    /// The facade over the CDR, which reads a visit back as FHIR.
    facade: Arc<Facade>,
    /// The source its messages come from.
    source: Arc<Source>,
}

/// One ADT message about the visit `VISIT-1`, its times on 25 September 2026.
#[derive(Clone, Copy)]
struct Adt<'a> {
    /// The trigger.
    event: &'a str,
    /// The control id.
    control: &'a str,
    /// EVN-2, the time of 25 September 2026 the event was recorded at.
    recorded: &'a str,
    /// PV1-3, the place.
    place: &'a str,
    /// PV1-44, the admission.
    admitted: &'a str,
    /// The patient's number.
    patient: &'a str,
    /// PID-29 and PID-30, the death.
    died: &'a str,
}

impl Adt<'_> {
    /// Returns the message.
    fn written(self) -> String {
        let Adt {
            event,
            control,
            recorded,
            place,
            admitted,
            patient,
            died,
        } = self;
        let died = if died.is_empty() {
            String::new()
        } else {
            format!("{}{died}", "|".repeat(21))
        };
        let structure = match event {
            "A03" => "ADT_A03",
            "A02" => "ADT_A02",
            "A11" | "A12" => "ADT_A09",
            _ => "ADT_A01",
        };
        let numbered = format!("{}VISIT-1", "|".repeat(16));
        let start = if admitted.is_empty() {
            String::new()
        } else {
            format!("{}{admitted}", "|".repeat(25))
        };
        [
            format!(
                "MSH|^~\\&|ADT|NORTHLAB|EHR|SOUTHCLINIC|20260925{recorded}+0200||ADT^{event}^{structure}|{control}|P|2.5.1"
            ),
            format!("EVN||20260925{recorded}+0200"),
            format!("PID|1||{patient}^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M{died}"),
            format!("PV1|1|I|{place}{numbered}{start}"),
        ]
        .join("\r")
    }
}

/// The admission every case starts from.
const ADMITTED: Adt<'static> = Adt {
    event: "A01",
    control: "ADT-1",
    recorded: "0900",
    place: "WARD-1^ROOM-1^BED-1",
    admitted: "202609250845+0200",
    patient: "synthetic-subject-0001",
    died: "",
};

impl Hospital {
    /// Starts the CDR with the shipped template and the face over it, `None`
    /// without the harness.
    async fn open() -> Result<Option<Self>, Box<dyn Error>> {
        let Some((postgres, store)) = crate::store::sealed_store().await? else {
            return Ok(None);
        };
        let cdr = containers::cdr().await?;
        crate::facade_e2e::upload_published(cdr.base_url(), TEMPLATE).await?;
        let client = CdrClient::new(&CdrConfig::new(cdr.base_url().parse()?))?;
        let set = programs::read_set(std::path::Path::new(MAPPING))?;
        let templates =
            programs::fetch_templates(std::slice::from_ref(&set), &client, None).await?;
        let compiled = programs::compile_sets(std::slice::from_ref(&set), &templates)?;
        let (pix, subject) = crate::support::per_identifier(&[]).await;
        let (names, term) = super::terminology_stub().await;
        let facade = Facade::new(
            compiled,
            Arc::new(MemoryStore::default()),
            client,
            Settings {
                base_url: String::from("http://ferrobridge.invalid/fhir"),
                ehr_policy: Policy::CreateOnFirstWrite,
                subject,
                system_id: String::from("ferrobridge.e2e"),
                language: String::from("en"),
                territory: String::from("GB"),
                ehr_status_system: None,
                custodian: crate::facade::custodian(),
            },
        );
        let facade = Arc::new(facade.with_translator(Translator::new(Some(term))));
        let mut lane = face_settings(false);
        let mut document = lane.source().clone();
        document["profiles"] =
            json!({"Encounter": ferrobridge_server::hl7v2::visit::stored::PROFILE});
        let source = Source::fixed(&Write {
            name: String::from("northlab-adt"),
            kind: Kind::Mllp,
            enabled: true,
            document: document.clone(),
        })?;
        let secrets = tempfile::tempdir()?;
        let sources = Arc::new(crate::inbound::store::sources(&store, secrets.path())?);
        crate::inbound::store::create(
            &sources,
            &Write {
                name: String::from("northlab-adt"),
                kind: Kind::Mllp,
                enabled: true,
                document,
            },
        )
        .await?;
        let inbox = InboxStore::new(store.pool().clone()).with_seal(store.seal().cloned());
        let routes: Arc<dyn Routes> = sources;
        let wiring = (lane.listeners, routes, Some(inbox), None);
        let serving = Serving::start_routed(Arc::clone(&facade), wiring, None).await?;
        Ok(Some(Self {
            cdr,
            _state: Box::new((postgres, store, secrets)),
            _answering: (pix, names),
            serving,
            facade,
            source: Arc::new(source),
        }))
    }

    /// Sends `adt` and returns the code it is answered with and the answer.
    async fn send(&self, adt: Adt<'_>) -> Result<(String, String), Box<dyn Error>> {
        self.answered(adt.written().as_bytes(), adt.control).await
    }

    /// Tries `adt` as a message of its source.
    async fn tried(&self, adt: Adt<'_>) -> Result<Tried, Box<dyn Error>> {
        let message = adt.written();
        let on_behalf = ihe_atna::user::OnBehalfOf::System;
        Ok(self
            .serving
            .face
            .try_message(&self.source, message.as_bytes(), &on_behalf)
            .await?)
    }

    /// Sends `message` and returns its code and the whole answer.
    async fn answered(
        &self,
        message: &[u8],
        control: &str,
    ) -> Result<(String, String), Box<dyn Error>> {
        let ack = self.serving.send(message).await?;
        let code = segments(&ack, "MSA")
            .first()
            .and_then(|msa| msa.strip_suffix(&format!("|{control}")))
            .and_then(|msa| msa.strip_prefix("MSA|"))
            .ok_or_else(|| format!("no answer to {control}: {ack}"))?
            .to_owned();
        Ok((code, ack))
    }

    /// Returns the uid and the body of every standing composition.
    async fn compositions(&self) -> Result<Vec<(String, Value)>, Box<dyn Error>> {
        let answered = reqwest::Client::new()
            .post(format!("{}/query/aql", self.cdr.base_url()))
            .json(&json!({"q": "SELECT c/uid/value, c FROM EHR e CONTAINS COMPOSITION c"}))
            .send()
            .await?;
        let status = answered.status();
        let body: Value = answered.json().await?;
        if !status.is_success() {
            return Err(format!("the query is answered {status}: {body}").into());
        }
        body["rows"]
            .as_array()
            .ok_or("rows")?
            .iter()
            .map(|row| {
                let uid = row[0].as_str().ok_or("a uid")?.to_owned();
                Ok((uid, row[1].clone()))
            })
            .collect()
    }

    /// Returns how many versions the CDR keeps of `composition`.
    async fn versions(&self, composition: &Value) -> Result<usize, Box<dyn Error>> {
        let base = self.cdr.base_url();
        let http = reqwest::Client::new();
        let found: Value = http
            .post(format!("{base}/query/aql"))
            .json(&json!({"q": "SELECT e/ehr_id/value FROM EHR e CONTAINS COMPOSITION c"}))
            .send()
            .await?
            .json()
            .await?;
        let ehr = found["rows"][0][0].as_str().ok_or("an EHR")?;
        let uid = composition["uid"]["value"].as_str().ok_or("a uid")?;
        let container = uid.split("::").next().ok_or("a container")?;
        let history: Value = http
            .get(format!(
                "{base}/ehr/{ehr}/versioned_composition/{container}/revision_history"
            ))
            .header("Accept", "application/json")
            .send()
            .await?
            .json()
            .await?;
        Ok(history["items"].as_array().ok_or("the items")?.len())
    }

    /// Returns the visit as an R4 `Encounter`, read through the facade.
    async fn encounter(&self) -> Result<Value, Box<dyn Error>> {
        let store = self.facade.store();
        let sender = Issuer::Sender {
            application: "ADT",
            facility: "NORTHLAB",
        };
        let key = Key::of::<VisitRecord>(store, sender, "VISIT-1");
        let visit = placed::read::<VisitRecord>(store, &key).await?;
        let id = visit
            .and_then(|visit| visit.record.encounter)
            .ok_or("a stored visit")?;
        let request =
            http::Request::get(format!("/fhir/Encounter/{id}")).body(axum::body::Body::empty())?;
        let app = crate::facade_e2e::app(&self.facade);
        let (status, encounter) = crate::facade_e2e::call(app, request).await?;
        assert_eq!(http::StatusCode::OK, status, "{encounter}");
        Ok(encounter)
    }

    /// Asserts that the visit holds the death at 11:55 and reads back as an
    /// `Encounter` with it, `status` and `period`.
    async fn reads_dead(&self, status: &str, period: &Value) -> Result<(), Box<dyn Error>> {
        const AT: &str = "2026-09-25T11:55:00+02:00";
        let (_, composition) = self.visit().await?;
        let mut deaths = Vec::new();
        crate::operations::hl7v2_laboratory::nodes(&composition, "at0092", &mut deaths);
        let times: Vec<_> = deaths
            .iter()
            .map(|death| &death["value"]["value"])
            .collect();
        assert_eq!(vec![&json!(AT)], times, "the composition holds the death");
        let encounter = self.encounter().await?;
        assert_eq!(json!(status), encounter["status"], "{encounter}");
        assert_eq!(*period, encounter["period"], "{encounter}");
        assert_eq!(
            json!([{"url": DEATH, "valueDateTime": AT}]),
            encounter["extension"],
            "the death goes out with the visit"
        );
        Ok(())
    }

    /// Returns the one standing composition with the number of its version.
    async fn visit(&self) -> Result<(String, Value), Box<dyn Error>> {
        let mut found = self.compositions().await?;
        let (uid, composition) = found.pop().ok_or("a composition")?;
        assert!(found.is_empty(), "one composition per visit: {found:?}");
        let version = uid.rsplit("::").next().ok_or("a version")?.to_owned();
        Ok((version, composition))
    }
}

/// Asserts `answer` is an acceptance.
fn accepted((code, ack): &(String, String)) {
    assert_eq!("AA", code, "{ack}");
}

#[tokio::test]
async fn a_stay_is_one_composition_with_a_version_for_each_change() -> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    accepted(&hospital.send(ADMITTED).await?);
    let (version, opened) = hospital.visit().await?;
    assert_eq!("1", version);
    let context = &opened["context"];
    assert_eq!(
        json!("2026-09-25T08:45:00+02:00"),
        context["start_time"]["value"]
    );
    assert_eq!(json!("WARD-1, ROOM-1, BED-1"), context["location"]);
    assert_eq!(Value::Null, context["end_time"]);
    let numbers = &opened["feeder_audit"]["originating_system_item_ids"];
    assert!(
        numbers.to_string().contains("VISIT-1"),
        "the visit number is named: {numbers}"
    );

    let moved = Adt {
        event: "A02",
        control: "ADT-2",
        recorded: "1000",
        place: "WARD-2^ROOM-7",
        admitted: "",
        ..ADMITTED
    };
    accepted(&hospital.send(moved).await?);
    let (version, composition) = hospital.visit().await?;
    assert_eq!("2", version);
    let context = &composition["context"];
    assert_eq!(json!("WARD-2, ROOM-7"), context["location"]);
    assert_eq!(
        json!("2026-09-25T08:45:00+02:00"),
        context["start_time"]["value"],
        "what the message leaves out stays"
    );

    accepted(&hospital.send(moved).await?);
    assert_eq!("2", hospital.visit().await?.0, "a repeat stores nothing");

    let left = Adt {
        event: "A03",
        control: "ADT-3",
        recorded: "1200",
        place: "",
        admitted: "",
        died: "20260925115500+0200|Y",
        ..ADMITTED
    };
    accepted(&hospital.send(left).await?);
    let (version, composition) = hospital.visit().await?;
    assert_eq!("3", version);
    let context = &composition["context"];
    assert_eq!(
        json!("2026-09-25T12:00:00+02:00"),
        context["end_time"]["value"]
    );
    assert_eq!(json!("WARD-2, ROOM-7"), context["location"]);
    let period = json!({
        "start": "2026-09-25T08:45:00+02:00",
        "end": "2026-09-25T12:00:00+02:00",
    });
    hospital.reads_dead("finished", &period).await?;

    let back = Adt {
        event: "A13",
        control: "ADT-4",
        recorded: "1300",
        place: "",
        admitted: "",
        ..ADMITTED
    };
    accepted(&hospital.send(back).await?);
    let (version, composition) = hospital.visit().await?;
    assert_eq!("4", version);
    assert_eq!(Value::Null, composition["context"]["end_time"]);
    let period = json!({"start": "2026-09-25T08:45:00+02:00"});
    hospital.reads_dead("in-progress", &period).await?;
    assert_eq!(
        4,
        hospital.versions(&composition).await?,
        "every version stays"
    );
    hospital.serving.stop().await
}

/// Returns what `composition` says of the visit beside its context: the entries
/// without their own ids, and who takes part.
fn told(composition: &Value) -> (Vec<Option<String>>, Value) {
    let mut texts = Vec::new();
    for id in ["at0002", "at0004"] {
        let mut found = Vec::new();
        crate::operations::hl7v2_laboratory::nodes(composition, id, &mut found);
        texts.extend(
            found
                .iter()
                .map(|element| element["value"]["value"].as_str().map(str::to_owned)),
        );
    }
    texts.push(
        composition["context"]["health_care_facility"]["name"]
            .as_str()
            .map(str::to_owned),
    );
    (texts, composition["context"]["participations"].clone())
}

#[tokio::test]
async fn a_change_leaves_everything_it_does_not_name_as_it_stands() -> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    let message = |event: &str, structure: &str, control: &str, visit: &str, more: &str| {
        format!(
            "MSH|^~\\&|ADT|NORTHLAB|EHR|SOUTHCLINIC|202609250{control}+0200||ADT^{event}^{structure}|{control}|P|2.5.1\rEVN||202609250{control}+0200\rPID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M\r{visit}{more}"
        )
    };
    let numbered = format!("{}VISIT-1{}NORTHLAB", "|".repeat(12), "|".repeat(20));
    let full = message(
        "A01",
        "ADT_A01",
        "900",
        &format!("PV1|1|I|WARD-1|R|||DR-1^Doctor^Dana^^^^^^&2.999.7&ISO{numbered}"),
        "\rPV2|||^Synthetic reason",
    );
    accepted(&hospital.answered(full.as_bytes(), "900").await?);
    let (_, opened) = hospital.visit().await?;
    let before = told(&opened);
    assert_eq!(
        [
            "inpatient encounter",
            "Routine",
            "Synthetic reason",
            "NORTHLAB"
        ]
        .map(|text| Some(text.to_owned())),
        before.0.as_slice()
    );
    let doctors = before.1.as_array().map(Vec::len);
    assert_eq!(Some(1), doctors, "{}", before.1);
    let doctor = &before.1[0]["performer"];
    assert_eq!(json!("Dana Doctor"), doctor["name"], "{doctor}");
    let number = &doctor["identifiers"][0];
    // NOTE: HL7 v2.5.1 chapter 2, `HD`: with no HD.1 the universal id HD.2 names the authority, by the
    // type of HD.3; the v2-to-FHIR guide writes it as a URI (`datatype-hd-to-uri`).
    assert_eq!(
        (json!("DR-1"), json!("urn:oid:2.999.7")),
        (number["id"].clone(), number["issuer"].clone())
    );

    let numbered = format!("{}VISIT-1", "|".repeat(16));
    let moved = message(
        "A02",
        "ADT_A02",
        "930",
        &format!("PV1|1||WARD-2{numbered}"),
        "",
    );
    accepted(&hospital.answered(moved.as_bytes(), "930").await?);
    let (version, composition) = hospital.visit().await?;
    assert_eq!("2", version);
    assert_eq!(json!("WARD-2"), composition["context"]["location"]);
    assert_eq!(before, told(&composition));
    hospital.serving.stop().await
}

#[tokio::test]
async fn an_older_message_that_arrives_late_changes_nothing() -> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    accepted(&hospital.send(ADMITTED).await?);
    let moved = |control, recorded, place| Adt {
        event: "A02",
        control,
        recorded,
        place,
        admitted: "",
        ..ADMITTED
    };
    accepted(&hospital.send(moved("ADT-3", "1100", "WARD-3")).await?);
    accepted(&hospital.send(moved("ADT-2", "1000", "WARD-2")).await?);
    let (version, composition) = hospital.visit().await?;
    assert_eq!("2", version);
    assert_eq!(json!("WARD-3"), composition["context"]["location"]);
    hospital.serving.stop().await
}

#[tokio::test]
async fn a_cancelled_admission_is_withdrawn_and_the_wrong_patient_withdraws_nothing()
-> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    accepted(&hospital.send(ADMITTED).await?);
    let cancel = Adt {
        event: "A11",
        control: "ADT-2",
        recorded: "0930",
        ..ADMITTED
    };
    let (code, ack) = hospital
        .send(Adt {
            control: "ADT-9",
            patient: "synthetic-subject-0002",
            ..cancel
        })
        .await?;
    assert_eq!("AE", code, "{ack}");
    assert!(ack.contains("PV1^1^19"), "{ack}");
    assert_eq!("1", hospital.visit().await?.0);

    accepted(&hospital.send(cancel).await?);
    assert_eq!(0, hospital.compositions().await?.len());
    accepted(&hospital.send(cancel).await?);
    hospital.serving.stop().await
}

#[tokio::test]
async fn a_change_to_an_unknown_visit_is_refused_and_a_result_opens_none()
-> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    let (code, ack) = hospital
        .send(Adt {
            event: "A03",
            admitted: "",
            ..ADMITTED
        })
        .await?;
    assert_eq!("AE", code, "{ack}");
    assert!(ack.contains("PV1^1^44"), "{ack}");

    let result = String::from_utf8(super::adt_a01("ADT-7"))?
        .replace("ADT^A01^ADT_A01", "ADT^A05^ADT_A05")
        .replace("BED-1", &format!("BED-1{}VISIT-1", "|".repeat(16)));
    let (_code, _ack) = hospital.answered(result.as_bytes(), "ADT-7").await?;
    assert_eq!(0, hospital.compositions().await?.len());
    hospital.serving.stop().await
}

/// Messages without PV1-44 and PV1-45, sent again hours later (#3244).
#[tokio::test]
async fn a_message_sent_again_moves_no_time_of_the_visit() -> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    let told = |event, control, recorded| Adt {
        event,
        control,
        recorded,
        admitted: "",
        ..ADMITTED
    };
    for adt in [
        told("A04", "ADT-1", "0900"),
        told("A01", "ADT-2", "1000"),
        told("A03", "ADT-3", "1200"),
        told("A03", "ADT-4", "1500"),
    ] {
        accepted(&hospital.send(adt).await?);
    }
    let trial = hospital.tried(told("A01", "ADT-5", "1700")).await?;
    assert!(
        trial
            .losses
            .iter()
            .any(|loss| loss.what.starts_with("the visit has ended and stays so")),
        "a trial says so too: {trial:?}"
    );
    let again = hospital.send(told("A01", "ADT-5", "1700")).await?;
    accepted(&again);
    assert!(
        segments(&again.1, "ERR")
            .iter()
            .any(|err| { err.contains("|W|") && err.contains("the visit has ended and stays so") }),
        "the sender is told to look: {}",
        again.1
    );
    let (_, composition) = hospital.visit().await?;
    let context = &composition["context"];
    assert_eq!(
        json!("2026-09-25T09:00:00+02:00"),
        context["start_time"]["value"]
    );
    assert_eq!(
        json!("2026-09-25T12:00:00+02:00"),
        context["end_time"]["value"]
    );

    let back = Adt {
        admitted: "202609251730+0200",
        ..told("A01", "ADT-6", "1735")
    };
    let (code, ack) = hospital.send(back).await?;
    assert_eq!("AE", code, "{ack}");
    hospital.serving.stop().await
}

#[tokio::test]
async fn a_trial_says_what_a_message_would_do_to_its_visit_and_does_none_of_it()
-> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    let opened = hospital.tried(ADMITTED).await?;
    assert!(opened.refused.is_none(), "{opened:?}");
    assert_eq!(Some(Visit::Opened), opened.visit);
    assert_eq!(1, opened.compositions.len(), "{opened:?}");
    assert_eq!(0, hospital.compositions().await?.len());
    accepted(&hospital.send(ADMITTED).await?);

    let moved = Adt {
        event: "A02",
        control: "ADT-2",
        recorded: "0915",
        place: "WARD-2^ROOM-2^BED-2",
        admitted: "",
        ..ADMITTED
    };
    let changed = hospital.tried(moved).await?;
    assert!(changed.refused.is_none(), "{changed:?}");
    assert_eq!(Some(Visit::Changed), changed.visit);
    let whole = changed.compositions.first().ok_or("the visit")?;
    assert!(
        whole.composition.get().contains("WARD-2"),
        "the composition is the whole visit as it would stand"
    );

    let cancel = Adt {
        event: "A11",
        control: "ADT-3",
        recorded: "0930",
        ..ADMITTED
    };
    let another = Adt {
        control: "ADT-9",
        patient: "synthetic-subject-0002",
        ..cancel
    };
    let refused = hospital.tried(another).await?.refused.ok_or("a refusal")?;
    assert_eq!(Acknowledgment::Error, refused.code);
    let (code, ack) = hospital.send(another).await?;
    assert_eq!("AE", code, "{ack}");
    let error = refused.errors.first().ok_or("an error")?;
    assert!(ack.contains(&error.text), "{}: {ack}", error.text);

    let withdrawn = hospital.tried(cancel).await?;
    assert!(withdrawn.refused.is_none(), "{withdrawn:?}");
    assert_eq!(Some(Visit::Withdrawn), withdrawn.visit);
    assert!(withdrawn.compositions.is_empty(), "{withdrawn:?}");
    assert_eq!("1", hospital.visit().await?.0, "the visit stands as it was");
    accepted(&hospital.send(cancel).await?);
    hospital.serving.stop().await
}
