// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Laboratory messages through the face into the reference CDR, with the
//! shipped laboratory mapping and template: a corrected result takes the place
//! of the one it corrects, and the rest of its report stays (HL7 v2.5.1
//! §7.4.2.11 and table 0085, #3073). The cases run only when
//! `FERROBRIDGE_E2E=1` admits the harness. Every person, number and value is
//! invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

mod again;
mod another;
mod apart;
mod beside;
mod culture;
mod culture_changed;
mod devices;
pub(super) mod disputed;
mod doctors;
mod earlier;
mod ended;
mod files;
mod ids;
mod inactive;
mod inr;
mod kept;
mod local_codes;
mod local_values;
mod meanwhile;
mod merged;
pub(super) mod moved;
mod none;
mod observers;
mod overruled;
mod overruled_beside;
mod partly;
mod pending;
mod remarked;
mod resent;
mod settled;
mod sources;
mod specimens;
mod statuses;
mod times;
mod tried;
mod unitless;
mod unnamed;
mod untold;
mod untraced;
mod withdrawn;
mod withdrawn_beside;

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::{Facade, Settings, programs, search};
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::store::{MemoryStore, Store};
use ferrobridge_server::sources::Source;
use ferrobridge_server::terminology::Translator;
use ferrobridge_testkit::containers;
use serde_json::{Value, json};

use super::{Serving, face_settings, segments};
use crate::operations::hl7v2_laboratory::nodes;

/// The shipped mapping.
const MAPPING: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/hl7v2-laboratory"
);

/// The shipped template.
const TEMPLATE: &str = include_str!(
    "../../../../../../crates/eehrxf/templates/hl7v2-laboratory/ferrobridge_laboratory_report.opt"
);

/// The profile the face claims for a laboratory report.
const PROFILE: &str = "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-laboratory-report";

/// The concept map of the tests of a site, which the stub terminology server holds.
const MAPPED: &str = "https://example.org/fhir/ConceptMap/local-tests";

/// The test codes of the cases.
const POTASSIUM: &str = "2823-3";
/// Sodium.
const SODIUM: &str = "2951-2";
/// Chloride.
const CHLORIDE: &str = "2075-0";

/// The face over a CDR of its own.
struct Laboratory {
    /// The CDR, held so it keeps running.
    cdr: containers::Cdr,
    /// The identity source and the terminology server, held so they keep answering.
    answering: (wiremock::MockServer, wiremock::MockServer),
    /// The facade the face stores through.
    facade: Arc<Facade>,
    /// The face.
    serving: Serving,
    /// The source its messages are tried as.
    source: Arc<Source>,
}

/// One message with one order.
#[derive(Clone, Copy)]
struct Oru<'a> {
    /// The control id.
    control: &'a str,
    /// The minute after 14:00 of 25 September 2026 the message was made.
    minute: u8,
    /// OBR-3, the filler order number.
    filler: &'a str,
    /// OBR-25, the status of the report.
    status: &'a str,
    /// The patient's number.
    patient: &'a str,
    /// Each result: its code, its value and OBX-11.
    results: &'a [(&'a str, &'a str, &'a str)],
    /// The comment of the last result (NTE-3), empty for none.
    comment: &'a str,
    /// OBR-7, the hour of 25 September 2026 the specimen was taken, `day` for that
    /// day alone, empty for none.
    collected: &'a str,
    /// OBX-14 of each result, the hour of that day it was measured, empty or left
    /// out for none.
    measured: &'a [&'a str],
    /// Whether OBX-14 leaves the seconds out.
    to_the_minute: bool,
    /// SPM-17, the hour of that day each specimen was taken, empty for none.
    drawn: &'a str,
    /// The number of each specimen (SPM-2).
    specimens: &'a [&'a str],
    /// The body site of each specimen (SPM-8), empty for none.
    site: &'a str,
    /// OBX-16 of each result, who is responsible for it, empty for none.
    observer: &'a str,
}

/// The panel every case starts from: potassium 5.4 and sodium 140, final.
const PANEL: Oru<'static> = Oru {
    control: "ORU-1",
    minute: 10,
    filler: "FILLED-1",
    status: "F",
    patient: "synthetic-subject-0001",
    results: &[(POTASSIUM, "5.4", "F"), (SODIUM, "140", "F")],
    comment: "",
    collected: "12",
    measured: &[],
    to_the_minute: false,
    drawn: "",
    specimens: &[],
    site: "",
    observer: "",
};

/// The correction of the potassium of [`PANEL`] alone.
const CORRECTED: Oru<'static> = Oru {
    control: "ORU-2",
    minute: 20,
    status: "C",
    results: &[(POTASSIUM, "4.5", "C")],
    ..PANEL
};

/// One result of a report: its code, its value and its status.
type Analyte = (String, f64, String);

/// The tests of a report, the time of its event and its specimens.
type Framed = (Vec<String>, String, Vec<&'static str>);

/// Returns the result of `code` with `value` and `status`.
fn analyte(code: &str, value: f64, status: &str) -> Analyte {
    (code.to_owned(), value, status.to_owned())
}

impl Oru<'_> {
    /// Returns the message as it goes over the wire.
    fn message(self) -> String {
        let Oru {
            control,
            minute,
            filler,
            status,
            patient,
            results,
            comment,
            collected,
            measured,
            to_the_minute,
            drawn,
            specimens,
            site,
            observer,
        } = self;
        let hour = |hour: &str| match hour {
            "" => String::new(),
            "day" => String::from("20260925"),
            hour => format!("20260925{hour}0000+0200"),
        };
        let (collected, drawn) = (hour(collected), hour(drawn));
        let mut message = vec![
            format!(
                "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|2026092514{minute:02}00+0200||ORU^R01^ORU_R01|{control}|P|2.5.1"
            ),
            format!("PID|1||{patient}^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M"),
            format!(
                "OBR|1|PLACED-1|{filler}|PANEL^Synthetic panel^L|||{collected}|||||||||DR-1^Doctor^Dana^^^^^^NORTHLAB|||||||||{status}"
            ),
        ];
        message.extend((1_usize..).zip(results).map(|(place, (code, value, status))| {
            let measured = hour(measured.get(place - 1).copied().unwrap_or_default());
            let measured = if to_the_minute {
                measured.replace("0000+", "00+")
            } else {
                measured
            };
            let observer = if observer.is_empty() {
                String::new()
            } else {
                format!("||{observer}")
            };
            format!(
                "OBX|{place}|NM|{code}^Synthetic {code}^LN||{value}|mmol/L|||||{status}|||{measured}{observer}"
            )
        }));
        if !comment.is_empty() {
            message.push(format!("NTE|1||{comment}"));
        }
        message.extend((1..).zip(specimens).map(|(place, number)| {
            format!("SPM|{place}|{number}||BLD^Whole blood^HL70487||||{site}|||P||||||{drawn}")
        }));
        message.join("\r") + "\r"
    }
}

impl Laboratory {
    /// Starts the CDR with the shipped template and the face over it, `None`
    /// without the harness.
    async fn open() -> Result<Option<Self>, Box<dyn Error>> {
        Self::open_under(Policy::CreateOnFirstWrite).await
    }

    /// Starts what [`Laboratory::open`] starts, making EHRs as `ehr_policy` says.
    async fn open_under(ehr_policy: Policy) -> Result<Option<Self>, Box<dyn Error>> {
        Self::open_listing(ehr_policy, None).await
    }

    /// Starts what [`Laboratory::open_under`] starts, with `failures` as the queue.
    async fn open_listing(
        ehr_policy: Policy,
        failures: Option<Arc<Queue>>,
    ) -> Result<Option<Self>, Box<dyn Error>> {
        Self::open_with(ehr_policy, Arc::new(MemoryStore::default()), failures).await
    }

    /// Starts what [`Laboratory::open_under`] starts, over the identity map `map`.
    async fn open_over(
        ehr_policy: Policy,
        map: Arc<dyn Store>,
    ) -> Result<Option<Self>, Box<dyn Error>> {
        Self::open_with(ehr_policy, map, None).await
    }

    /// Starts the CDR and the face over `map`, with `failures` as the queue.
    async fn open_with(
        ehr_policy: Policy,
        map: Arc<dyn Store>,
        failures: Option<Arc<Queue>>,
    ) -> Result<Option<Self>, Box<dyn Error>> {
        Self::open_on(TEMPLATE, ehr_policy, map, failures).await
    }

    /// Starts what [`Laboratory::open_with`] starts, over a CDR that holds `template` in the
    /// place of the shipped one.
    async fn open_on(
        template: &str,
        ehr_policy: Policy,
        map: Arc<dyn Store>,
        failures: Option<Arc<Queue>>,
    ) -> Result<Option<Self>, Box<dyn Error>> {
        if !containers::e2e_enabled() {
            return Ok(None);
        }
        let cdr = containers::cdr().await?;
        let address = cdr.base_url().to_owned();
        let kept = (ehr_policy, template);
        let opened = Self::open_at((cdr, &address), kept, map, failures);
        Box::pin(opened).await.map(Some)
    }

    /// Starts what [`Laboratory::open_on`] starts over `cdr`, which the bridge reaches at
    /// `address`.
    async fn open_at(
        (cdr, address): (containers::Cdr, &str),
        (ehr_policy, template): (Policy, &str),
        map: Arc<dyn Store>,
        failures: Option<Arc<Queue>>,
    ) -> Result<Self, Box<dyn Error>> {
        crate::facade_e2e::upload_published(cdr.base_url(), template).await?;
        let client = CdrClient::new(&CdrConfig::new(address.parse()?))?;
        let set = programs::read_set(std::path::Path::new(MAPPING))?;
        let templates =
            programs::fetch_templates(std::slice::from_ref(&set), &client, None).await?;
        let compiled = programs::compile_sets(std::slice::from_ref(&set), &templates)?;
        let catalog = search::load(std::path::Path::new(MAPPING), &compiled)?;
        let (pix, subject) = crate::support::per_identifier(&[]).await;
        let (names, term) = super::terminology_stub().await;
        let facade = Facade::new(
            compiled,
            map,
            client,
            Settings {
                base_url: String::from("http://ferrobridge.invalid/fhir"),
                ehr_policy,
                subject,
                system_id: String::from("ferrobridge.e2e"),
                language: String::from("en"),
                territory: String::from("GB"),
                ehr_status_system: None,
                custodian: crate::facade::custodian(),
            },
        );
        let facade = Arc::new(
            facade
                .with_translator(Translator::new(Some(term)))
                .with_search(catalog, search::Limits::default()),
        );
        let (serving, source) = Self::serve(Arc::clone(&facade), failures).await?;
        Ok(Self {
            cdr,
            answering: (pix, names),
            facade,
            serving,
            source,
        })
    }

    /// Starts the face over `facade`, with `failures` as the queue, and returns it with the
    /// source its messages are tried as.
    async fn serve(
        facade: Arc<Facade>,
        failures: Option<Arc<Queue>>,
    ) -> Result<(Serving, Arc<Source>), Box<dyn Error>> {
        let mut lane = face_settings(false);
        lane.source()["profiles"] = json!({ "DiagnosticReport": PROFILE });
        let source = super::trial::source(&lane, true)?;
        let routes = lane.routes()?;
        let wiring = (lane.listeners, routes, lane.inbox, failures);
        let serving = Serving::start_routed(facade, wiring, None).await?;
        Ok((serving, source))
    }

    /// Sends `oru` and returns the code it is answered with and the answer.
    async fn send(&self, oru: Oru<'_>) -> Result<(String, String), Box<dyn Error>> {
        let control = oru.control;
        let ack = self.serving.send(oru.message().as_bytes()).await?;
        let code = segments(&ack, "MSA")
            .first()
            .and_then(|msa| msa.strip_suffix(&format!("|{control}")))
            .and_then(|msa| msa.strip_prefix("MSA|"))
            .ok_or_else(|| format!("no answer to {control}: {ack}"))?
            .to_owned();
        Ok((code, ack))
    }

    /// Sends `oru`, which is accepted.
    async fn accepted(&self, oru: Oru<'_>) -> Result<(), Box<dyn Error>> {
        let (code, ack) = self.send(oru).await?;
        assert_eq!("AA", code, "{ack}");
        Ok(())
    }

    /// Sends `oru`, which is refused with a text that holds `why`, once a trial
    /// said the same.
    async fn refused(&self, oru: Oru<'_>, why: &str) -> Result<(), Box<dyn Error>> {
        let tried = Box::pin(self.tried(oru)).await?;
        let refused = tried.refused.ok_or("the trial refuses it")?;
        assert!(
            refused.errors.iter().any(|error| error.text.contains(why)),
            "a trial says {why}: {refused:?}"
        );
        let (code, ack) = self.send(oru).await?;
        assert_eq!("AE", code, "{ack}");
        assert!(ack.contains(why), "the sender is told {why}: {ack}");
        Ok(())
    }

    /// Returns the rows of `query`.
    async fn rows(&self, query: &str) -> Result<Vec<Value>, Box<dyn Error>> {
        let answered = reqwest::Client::new()
            .post(format!("{}/query/aql", self.cdr.base_url()))
            .json(&json!({ "q": query }))
            .send()
            .await?;
        let status = answered.status();
        let body: Value = answered.json().await?;
        if !status.is_success() {
            return Err(format!("the query is answered {status}: {body}").into());
        }
        Ok(body["rows"].as_array().ok_or("rows")?.clone())
    }

    /// Returns each standing report: the number of its version and its results.
    async fn reports(&self) -> Result<Vec<(String, Vec<Analyte>)>, Box<dyn Error>> {
        self.reports_where("").await
    }

    /// Returns each standing report that meets `condition`, the rest of an AQL
    /// query, as [`Laboratory::reports`] does.
    async fn reports_where(
        &self,
        condition: &str,
    ) -> Result<Vec<(String, Vec<Analyte>)>, Box<dyn Error>> {
        let query = format!("SELECT c/uid/value, c FROM EHR e CONTAINS COMPOSITION c {condition}");
        self.rows(query.trim_end())
            .await?
            .iter()
            .map(|row| {
                let uid = row[0].as_str().ok_or("a uid")?;
                let version = uid.rsplit("::").next().ok_or("a version")?.to_owned();
                Ok((version, analytes(&row[1])?))
            })
            .collect()
    }

    /// Returns what each standing report says of all its results: its tests, the
    /// time of the event that holds them and the number of each specimen.
    async fn frames(&self) -> Result<Vec<Framed>, Box<dyn Error>> {
        let mut found = self
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?
            .iter()
            .map(|row| {
                let tests = analytes(&row[0])?
                    .into_iter()
                    .map(|(code, ..)| code)
                    .collect();
                let time = row[0]
                    .pointer("/content/0/data/events/0/time/value")
                    .and_then(Value::as_str)
                    .ok_or("the event has its time")?;
                let mut held = Vec::new();
                nodes(&row[0], "openEHR-EHR-CLUSTER.specimen.v1", &mut held);
                let numbers = held
                    .iter()
                    .flat_map(|specimen| {
                        let text = specimen.to_string();
                        ["SPC-A", "SPC-B"]
                            .into_iter()
                            .filter(move |number| text.contains(number))
                    })
                    .collect();
                Ok((tests, time.to_owned(), numbers))
            })
            .collect::<Result<Vec<Framed>, Box<dyn Error>>>()?;
        found.sort();
        Ok(found)
    }

    /// Returns the one standing report.
    async fn report(&self) -> Result<(String, Vec<Analyte>), Box<dyn Error>> {
        let mut found = self.reports().await?;
        let report = found.pop().ok_or("a report")?;
        assert!(found.is_empty(), "one report for the order: {found:?}");
        Ok(report)
    }

    /// Returns the results of the first version of the one report, and the
    /// change type of each of its versions.
    async fn first_version(&self) -> Result<(Vec<Analyte>, Vec<String>), Box<dyn Error>> {
        let rows = self
            .rows("SELECT e/ehr_id/value, c/uid/value FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let ehr = rows[0][0].as_str().ok_or("an EHR")?;
        let uid = rows[0][1].as_str().ok_or("a uid")?;
        let (container, rest) = uid.split_once("::").ok_or("a version uid")?;
        let system = rest.split("::").next().ok_or("a system")?;
        let base = self.cdr.base_url();
        let read = |path: String| async move {
            let answered = reqwest::Client::new()
                .get(format!("{base}/ehr/{ehr}/{path}"))
                .header("Accept", "application/json")
                .send()
                .await?
                .error_for_status()?;
            Ok::<Value, Box<dyn Error>>(answered.json().await?)
        };
        let first = read(format!("composition/{container}::{system}::1")).await?;
        let history = read(format!(
            "versioned_composition/{container}/revision_history"
        ))
        .await?;
        let mut changes: Vec<(String, String)> = history["items"]
            .as_array()
            .ok_or("the items")?
            .iter()
            .map(|item| {
                let version = item["version_id"]["value"].as_str().unwrap_or_default();
                let change = &item["audits"][0]["change_type"]["defining_code"]["code_string"];
                (
                    version.to_owned(),
                    change.as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        changes.sort();
        let changes = changes.into_iter().map(|(_, change)| change).collect();
        Ok((analytes(&first)?, changes))
    }
}

/// Returns each result of `composition`, in its order.
fn analytes(composition: &Value) -> Result<Vec<Analyte>, Box<dyn Error>> {
    let mut found = Vec::new();
    nodes(
        composition,
        "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
        &mut found,
    );
    found
        .into_iter()
        .map(|analyte| {
            let at = |id: &str| {
                let mut held = Vec::new();
                nodes(analyte, id, &mut held);
                held.first().map(|node| node["value"].clone())
            };
            let name = at("at0024").ok_or("a name")?;
            let value = at("at0001").ok_or("a value")?;
            let status = at("at0005").ok_or("a status")?;
            Ok((
                name["defining_code"]["code_string"]
                    .as_str()
                    .ok_or("a code")?
                    .to_owned(),
                value["magnitude"].as_f64().ok_or("a magnitude")?,
                status["value"].as_str().ok_or("a status text")?.to_owned(),
            ))
        })
        .collect()
}

#[tokio::test]
async fn a_corrected_result_takes_the_place_of_the_old_one_in_its_report()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = vec![
        analyte(POTASSIUM, 5.4, "Final"),
        analyte(SODIUM, 140.0, "Final"),
    ];
    assert_eq!(
        (String::from("1"), before.clone()),
        laboratory.report().await?
    );

    laboratory.accepted(CORRECTED).await?;
    let after = vec![
        analyte(POTASSIUM, 4.5, "Corrected"),
        analyte(SODIUM, 140.0, "Final"),
    ];
    assert_eq!(
        (String::from("2"), after),
        laboratory.report().await?,
        "one report with one potassium, the corrected one, and the sodium as it was"
    );
    let (first, changes) = laboratory.first_version().await?;
    assert_eq!(before, first, "the version before stays readable");
    assert_eq!(vec!["249", "250"], changes, "a creation and an amendment");
    Ok(())
}

#[tokio::test]
async fn a_correction_sent_with_the_whole_report_replaces_the_report() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "4.5", "C"), (SODIUM, "140", "F")],
            ..CORRECTED
        })
        .await?;
    let after = vec![
        analyte(POTASSIUM, 4.5, "Corrected"),
        analyte(SODIUM, 140.0, "Final"),
    ];
    assert_eq!((String::from("2"), after), laboratory.report().await?);
    Ok(())
}

#[tokio::test]
async fn a_correction_after_a_correction_finds_the_result_again() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.accepted(CORRECTED).await?;
    for (control, minute, results, expected) in [
        ("ORU-3", 30, [(SODIUM, "141", "C")], (4.5, 141.0)),
        ("ORU-4", 40, [(POTASSIUM, "4.6", "C")], (4.6, 141.0)),
    ] {
        laboratory
            .accepted(Oru {
                control,
                minute,
                results: &results,
                ..CORRECTED
            })
            .await?;
        let (_, found) = laboratory.report().await?;
        assert_eq!(
            vec![
                analyte(POTASSIUM, expected.0, "Corrected"),
                analyte(SODIUM, expected.1, "Corrected"),
            ],
            found,
            "{control}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_correction_sent_twice_is_made_once() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.accepted(CORRECTED).await?;
    let made = laboratory.report().await?;
    laboratory.accepted(CORRECTED).await?;
    assert_eq!(made, laboratory.report().await?, "the same message");
    laboratory
        .accepted(Oru {
            control: "ORU-3",
            minute: 30,
            ..CORRECTED
        })
        .await?;
    assert_eq!(made, laboratory.report().await?, "under a new number");
    Ok(())
}

#[tokio::test]
async fn an_original_that_arrives_after_its_correction_changes_nothing()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(CORRECTED).await?;
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "5.4", "F")],
            ..PANEL
        })
        .await?;
    assert_eq!(
        (
            String::from("1"),
            vec![analyte(POTASSIUM, 4.5, "Corrected")]
        ),
        laboratory.report().await?
    );
    Ok(())
}

#[tokio::test]
async fn a_final_result_takes_the_place_of_its_preliminary_one() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            status: "P",
            results: &[(POTASSIUM, "5.4", "P")],
            ..PANEL
        })
        .await?;
    laboratory
        .accepted(Oru {
            status: "F",
            results: &[(POTASSIUM, "5.3", "F")],
            ..CORRECTED
        })
        .await?;
    assert_eq!(
        (String::from("2"), vec![analyte(POTASSIUM, 5.3, "Final")]),
        laboratory.report().await?
    );
    let (_, changes) = laboratory.first_version().await?;
    assert_eq!(vec!["249", "251"], changes, "a creation and a modification");
    Ok(())
}

#[tokio::test]
async fn a_result_that_comes_later_joins_the_report_of_its_order() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            results: &[
                (POTASSIUM, "5.4", "F"),
                (SODIUM, "140", "F"),
                (CHLORIDE, "101", "F"),
            ],
            ..PANEL
        })
        .await?;
    let whole = vec![
        analyte(POTASSIUM, 5.4, "Final"),
        analyte(SODIUM, 140.0, "Final"),
        analyte(CHLORIDE, 101.0, "Final"),
    ];
    assert_eq!(
        (String::from("2"), whole.clone()),
        laboratory.report().await?
    );
    laboratory
        .accepted(Oru {
            control: "ORU-3",
            minute: 30,
            results: &[(SODIUM, "140", "F"), (CHLORIDE, "101", "F")],
            ..PANEL
        })
        .await?;
    assert_eq!(
        (String::from("2"), whole),
        laboratory.report().await?,
        "what stands is not stored again"
    );
    Ok(())
}

#[tokio::test]
async fn a_result_of_another_patient_never_joins_a_report() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let (_, before) = laboratory.report().await?;
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            patient: "synthetic-subject-0002",
            results: &[(CHLORIDE, "101", "F")],
            ..PANEL
        })
        .await?;
    let mut found = laboratory.reports().await?;
    found.sort_by_key(|(_, results)| results.len());
    assert_eq!(
        vec![
            (String::from("1"), vec![analyte(CHLORIDE, 101.0, "Final")]),
            (String::from("1"), before),
        ],
        found,
        "a report for each patient, under one order number"
    );
    Ok(())
}

#[tokio::test]
async fn a_comment_stays_when_the_result_comes_again_without_it() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let warned = Oru {
        results: &[(POTASSIUM, "5.4", "F")],
        comment: "Synthetic haemolytic sample",
        ..PANEL
    };
    laboratory.accepted(warned).await?;
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            comment: "",
            ..warned
        })
        .await?;
    let rows = laboratory
        .rows("SELECT c/uid/value, c FROM EHR e CONTAINS COMPOSITION c")
        .await?;
    let [row] = rows.as_slice() else {
        return Err(format!("{} reports, not one", rows.len()).into());
    };
    assert!(
        row[0].as_str().is_some_and(|uid| uid.ends_with("::1")),
        "no new version: {row}"
    );
    assert!(
        row[1].to_string().contains("Synthetic haemolytic sample"),
        "the warning stands: {row}"
    );
    Ok(())
}

#[tokio::test]
async fn a_correction_dated_before_what_stands_is_shown_to_a_person() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.report().await?;
    laboratory
        .refused(
            Oru {
                minute: 5,
                ..CORRECTED
            },
            "this correction was not made",
        )
        .await?;
    assert_eq!(before, laboratory.report().await?);
    Ok(())
}

#[tokio::test]
async fn a_final_result_with_another_value_is_refused_and_the_old_one_stands()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.report().await?;
    laboratory
        .refused(
            Oru {
                status: "F",
                results: &[(POTASSIUM, "4.5", "F")],
                ..CORRECTED
            },
            "the old value still stands",
        )
        .await?;
    assert_eq!(before, laboratory.report().await?);
    Ok(())
}

#[tokio::test]
async fn a_correction_under_the_number_of_another_patient_changes_neither_record()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.report().await?;
    laboratory
        .refused(
            Oru {
                patient: "synthetic-subject-0002",
                ..CORRECTED
            },
            "another patient",
        )
        .await?;
    assert_eq!(before, laboratory.report().await?);
    Ok(())
}

#[tokio::test]
async fn a_correction_without_an_order_number_is_refused() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.report().await?;
    laboratory
        .refused(
            Oru {
                filler: "",
                ..CORRECTED
            },
            "this correction was not made; the old value still stands",
        )
        .await?;
    assert_eq!(before, laboratory.report().await?);
    Ok(())
}
