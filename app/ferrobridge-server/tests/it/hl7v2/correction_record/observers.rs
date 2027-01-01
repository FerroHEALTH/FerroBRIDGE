// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who is responsible for each result (OBX-16) once another person corrects a part of them
//! (#3722).
//!
//! HL7 v2.5.1 §7.4.2.16 makes the observer responsible for one observation, and a version has one
//! composer. So each result names its own (openEHR RM Common IM, `FEEDER_AUDIT_DETAILS.provider`);
//! that it stands there is our own design.

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::store::MemoryStore;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};

use crate::operations::hl7v2_laboratory::nodes;
use crate::support::{SOURCE_DOMAIN, pseudonym_of};

use super::culture::{CIPRO, ORGANISM, OXA};
use super::{CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, TEMPLATE};

/// [`PANEL`] with its observer.
pub(super) const OBSERVED: Oru<'static> = Oru {
    observer: "OBS-1^Observer^Olga^^^^^^NORTHLAB",
    ..PANEL
};

/// The observer of the correction.
const OMAR: &str = "OBS-7^Observer^Omar^^^^^^NORTHLAB";

/// Adds to `found` who each result below `value` names, by the code of its test.
fn gather(value: &Value, found: &mut BTreeMap<String, Option<String>>) {
    match value {
        Value::Object(members) => {
            let items = value["items"].as_array();
            let mut items = items.into_iter().flatten();
            let name = items.find(|item| item["archetype_node_id"] == "at0024");
            let code = name.and_then(|name| name["value"]["defining_code"]["code_string"].as_str());
            if let Some(code) = code {
                found.insert(code.to_owned(), observer_of(value));
            }
            members.values().for_each(|member| gather(member, found));
        }
        Value::Array(items) => items.iter().for_each(|item| gather(item, found)),
        _ => {}
    }
}

/// The culture `control` of `minute` with `results`: each its test, its sub-ID, its answer and its
/// observer.
fn culture(control: &str, minute: u8, results: &[(&str, &str, &str, &str)]) -> String {
    let head = Oru {
        control,
        minute,
        results: &[],
        ..PANEL
    };
    let lines = (1..)
        .zip(results)
        .map(|(place, (test, id, answer, observer))| {
            format!(
                "OBX|{place}|ST|{test}^Synthetic {test}^LN|{id}|{answer}||||||F|||||{observer}\r"
            )
        });
    head.message() + &lines.collect::<String>()
}

/// Returns who `node` names as its observer.
fn observer_of(node: &Value) -> Option<String> {
    let observer = &node["feeder_audit"]["originating_system_audit"]["provider"];
    observer["name"].as_str().map(str::to_owned)
}

impl Laboratory {
    /// Returns the one report.
    async fn one(&self) -> Result<Value, Box<dyn Error>> {
        let rows = self
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let [row] = rows.as_slice() else {
            return Err(format!("{} reports, not one", rows.len()).into());
        };
        Ok(row[0].clone())
    }

    /// Returns who provides the entry of the one report, and who else took part in it.
    async fn provided(&self) -> Result<(Option<String>, Vec<String>), Box<dyn Error>> {
        let report = self.one().await?;
        let entry = &report["content"][0];
        let name = |party: &Value| party["name"].as_str().map(str::to_owned);
        let others = entry["other_participations"].as_array();
        let others = others.into_iter().flatten();
        Ok((
            name(&entry["provider"]),
            others.filter_map(|one| name(&one["performer"])).collect(),
        ))
    }

    /// Has a client read the one report, change its potassium to 4.5 and send it back without any
    /// performer, and returns what it is told.
    pub(super) async fn potassium_changed(&self) -> Result<String, Box<dyn Error>> {
        self.potassium_edited(|result| result["valueQuantity"]["value"] = json!(4.5))
            .await
    }

    /// Has a client read the one report, `edit` each potassium of it and send it back without any
    /// performer, and returns what it is told.
    pub(super) async fn potassium_edited(
        &self,
        mut edit: impl FnMut(&mut Value),
    ) -> Result<String, Box<dyn Error>> {
        let found = self
            .read(&format!(
                "DiagnosticReport?patient=Patient/{}",
                pseudonym_of(SOURCE_DOMAIN, PANEL.patient)
            ))
            .await?;
        let mut report = found["entry"][0]["resource"].clone();
        let id = (report["id"].as_str())
            .ok_or_else(|| format!("no report: {found}"))?
            .to_owned();
        let mut contained = Vec::new();
        for (place, result) in (0..).zip(report["result"].as_array().ok_or("results")?) {
            let reference = result["reference"].as_str().ok_or("a reference")?;
            let (_, named) = reference.rsplit_once('/').ok_or("a result")?;
            let mut result = self.read(&format!("Observation/{named}")).await?;
            assert_eq!(
                "Olga Observer", result["performer"][0]["display"],
                "{result}"
            );
            if result["code"].to_string().contains(POTASSIUM) {
                edit(&mut result);
            }
            let members = result.as_object_mut().ok_or("a resource")?;
            members.remove("performer");
            members.insert(String::from("id"), json!(format!("result-{place}")));
            contained.push(result);
        }
        report["result"] = (0..contained.len())
            .map(|place| json!({"reference": format!("#result-{place}")}))
            .collect();
        report["contained"] = Value::Array(contained);
        let request = Request::put(format!("/fhir/DiagnosticReport/{id}"))
            .header("prefer", "return=OperationOutcome")
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(report.to_string()))?;
        Ok(self.fhir(request).await?.to_string())
    }

    /// Calls the facade with `request` and returns what it answers.
    async fn fhir(&self, request: Request<Body>) -> Result<Value, Box<dyn Error>> {
        let app = crate::facade_e2e::app(&self.facade);
        let (status, body) = crate::facade_e2e::call(app, request).await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        Ok(body)
    }

    /// Returns the resource at `path`, or what a search there finds.
    pub(super) async fn read(&self, path: &str) -> Result<Value, Box<dyn Error>> {
        self.fhir(Request::get(format!("/fhir/{path}")).body(Body::empty())?)
            .await
    }

    /// Returns the composer of the one report, and who each of its results names.
    pub(super) async fn observers(&self) -> Result<(String, Vec<Option<String>>), Box<dyn Error>> {
        let report = self.one().await?;
        let mut found = BTreeMap::new();
        gather(&report, &mut found);
        let composer = report["composer"]["name"].as_str().ok_or("a name")?;
        let observer = |code: &str| found.get(code).cloned().flatten();
        Ok((
            composer.to_owned(),
            vec![observer(POTASSIUM), observer(SODIUM)],
        ))
    }
}

/// The names of who stands with the potassium and with the sodium.
fn names(potassium: &str, sodium: &str) -> Vec<Option<String>> {
    vec![Some(potassium.to_owned()), Some(sodium.to_owned())]
}

#[tokio::test]
async fn a_correction_by_another_observer_stands_with_that_observer() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(OBSERVED).await?;
    let (code, ack) = laboratory
        .send(Oru {
            observer: OMAR,
            ..CORRECTED
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(
        !ack.contains("composer"),
        "who reported it is in the record: {ack}"
    );
    assert_eq!(
        (
            String::from("Olga Observer"),
            names("Omar Observer", "Olga Observer")
        ),
        laboratory.observers().await?,
        "the sodium is still of who reported it"
    );
    // openEHR RM EHR IM, ENTRY.provider: the composer is assumed where it names nobody, and Olga
    // did not report the potassium.
    let both = ["Omar Observer", "Olga Observer"].map(String::from);
    assert_eq!(
        (Some(String::from("LAB")), both.to_vec()),
        laboratory.provided().await?
    );
    laboratory
        .accepted(Oru {
            control: "ORU-3",
            minute: 30,
            results: &[(POTASSIUM, "4.6", "C"), (SODIUM, "141", "C")],
            observer: OMAR,
            ..CORRECTED
        })
        .await?;
    assert_eq!((None, Vec::new()), laboratory.provided().await?);
    Ok(())
}

#[tokio::test]
async fn a_result_sent_again_without_its_observer_keeps_the_one_it_has()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(OBSERVED).await?;
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "4.5", "C"), (SODIUM, "140", "F")],
            ..CORRECTED
        })
        .await?;
    let (_, observers) = laboratory.observers().await?;
    assert_eq!(
        vec![None, Some(String::from("Olga Observer"))],
        observers,
        "nobody is said to have reported the new potassium"
    );
    Ok(())
}

#[tokio::test]
async fn a_correction_of_every_result_takes_the_observer_it_names() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(OBSERVED).await?;
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "4.5", "C"), (SODIUM, "140", "F")],
            observer: OMAR,
            ..CORRECTED
        })
        .await?;
    assert_eq!(
        (
            String::from("Omar Observer"),
            names("Omar Observer", "Omar Observer")
        ),
        laboratory.observers().await?,
        "the message names Omar for both"
    );
    Ok(())
}

#[tokio::test]
async fn an_observer_who_comes_later_stands_with_the_value_that_nobody_was_named_for()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-2",
            minute: 20,
            observer: OMAR,
            ..PANEL
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(!ack.contains("not stored"), "{ack}");
    assert_eq!(
        names("Omar Observer", "Omar Observer"),
        laboratory.observers().await?.1
    );
    Ok(())
}

/// What the result says is its value with the comment, the flag and the range beside it, so one that
/// comes with another comment is another statement, which nobody is named for.
#[tokio::test]
async fn a_result_that_comes_again_with_a_comment_names_nobody() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(OBSERVED).await?;
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            comment: "Invented comment",
            ..PANEL
        })
        .await?;
    let (_, observers) = laboratory.observers().await?;
    assert_eq!(vec![Some(String::from("Olga Observer")), None], observers);
    Ok(())
}

#[tokio::test]
async fn two_isolates_that_say_the_same_keep_each_their_own_observer() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let olga = OBSERVED.observer;
    let first = [
        (ORGANISM, "1", "E. coli", olga),
        (CIPRO, "1", "S", olga),
        (ORGANISM, "2", "E. coli", OMAR),
        (CIPRO, "2", "S", OMAR),
    ];
    let ack = laboratory
        .serving
        .send(culture("ORU-1", 10, &first).as_bytes())
        .await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    let mut again = first
        .map(|(test, id, answer, _)| (test, id, answer, ""))
        .to_vec();
    again.push((OXA, "2", "R", ""));
    let ack = laboratory
        .serving
        .send(culture("ORU-2", 20, &again).as_bytes())
        .await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    let report = laboratory.one().await?;
    let mut results = Vec::new();
    nodes(
        &report,
        "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
        &mut results,
    );
    let observers: Vec<Option<String>> = results.into_iter().map(observer_of).collect();
    let of = |name: &str| Some(format!("{name} Observer"));
    assert_eq!(
        vec![of("Olga"), of("Olga"), of("Omar"), of("Omar"), None],
        observers,
        "{report}"
    );
    Ok(())
}

/// A client that reads the report HL7 v2 stored, changes the potassium and sends it back: the
/// sodium keeps its observer in the CDR, and nobody stands with the new potassium.
#[tokio::test]
async fn an_update_over_fhir_leaves_the_observer_of_what_it_does_not_change()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(OBSERVED).await?;
    let told = laboratory.potassium_changed().await?;
    assert!(told.contains("names nobody as its performer"), "{told}");
    assert!(!told.contains("Olga"), "no person is named: {told}");
    let (_, observers) = laboratory.observers().await?;
    assert_eq!(vec![None, Some(String::from("Olga Observer"))], observers);
    assert_eq!(
        (
            Some(String::from("LAB")),
            vec![String::from("Olga Observer")]
        ),
        laboratory.provided().await?,
        "the sodium comes from the laboratory still"
    );
    Ok(())
}

/// The composer of a report can be its only observer, and is assumed to have reported what its entry
/// holds (openEHR RM EHR IM, `ENTRY.provider`). A value that a client changed is not hers, also when
/// the laboratory then corrects it and names nobody.
#[tokio::test]
async fn a_value_a_client_changed_never_stands_under_the_observer_before()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let one = |value: &'static [(&'static str, &'static str, &'static str)]| Oru {
        results: value,
        ..OBSERVED
    };
    laboratory.accepted(one(&[(POTASSIUM, "5.4", "F")])).await?;
    assert_eq!((None, Vec::new()), laboratory.provided().await?);
    laboratory.potassium_changed().await?;
    let is_nobodys = |(provider, others): (Option<String>, Vec<String>)| {
        assert!(provider.is_some_and(|name| !name.contains("Olga")));
        assert!(others.is_empty(), "{others:?}");
    };
    is_nobodys(laboratory.provided().await?);
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            observer: "",
            status: "C",
            ..one(&[(POTASSIUM, "4.6", "C")])
        })
        .await?;
    is_nobodys(laboratory.provided().await?);
    Ok(())
}

/// The shipped template as a site can change it: the entry of the results takes no provider.
fn without_provider() -> String {
    let entry = "<rm_type_name>OBSERVATION</rm_type_name>";
    let (before, after) = TEMPLATE
        .split_once(entry)
        .expect("the template has an entry");
    let (occurrences, rest) = after
        .split_once("<node_id>at0000</node_id>")
        .expect("the entry has its node id");
    format!(
        "{before}{entry}{occurrences}<node_id>at0000</node_id>\
         <attributes xsi:type=\"C_SINGLE_ATTRIBUTE\">\
         <rm_attribute_name>provider</rm_attribute_name>\
         <existence><lower_included>true</lower_included><upper_included>true</upper_included>\
         <lower_unbounded>false</lower_unbounded><upper_unbounded>false</upper_unbounded>\
         <lower>0</lower><upper>0</upper></existence></attributes>{rest}"
    )
}

/// A site whose template forbids `ENTRY.provider` hears which attribute the record refuses, and
/// where it stands.
#[tokio::test]
async fn a_template_that_forbids_the_provider_is_named_in_the_refusal() -> Result<(), Box<dyn Error>>
{
    let map = Arc::new(MemoryStore::default());
    let template = without_provider();
    let opened = Laboratory::open_on(&template, Policy::CreateOnFirstWrite, map, None).await?;
    let Some(laboratory) = opened else {
        return Ok(());
    };
    laboratory.accepted(OBSERVED).await?;
    let omar = Oru {
        observer: OMAR,
        ..CORRECTED
    };
    let (code, told) = laboratory.send(omar).await?;
    assert_eq!("AE", code, "{told}");
    assert!(told.contains("/provider"), "the place is told: {told}");
    assert!(!told.contains("Omar"), "no person is named: {told}");
    Ok(())
}
