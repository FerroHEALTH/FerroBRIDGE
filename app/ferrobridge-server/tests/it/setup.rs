// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferrobridge check`: what each server lacks, and what to do about it. The
//! family demo runs the command against the real servers. No specification
//! governs a check of a set-up: our own design.

use std::collections::BTreeMap;
use std::error::Error;

use ferrobridge_server::config::{Config, Process, Settings};
use ferrobridge_server::mappings::shipped::Shipped;
use ferrobridge_server::setup::{Finding, Report, Verdict, check};
use serde_json::json;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The template of the shipped HL7 v2 laboratory set.
const LABORATORY: &str = "ferrobridge_laboratory_report";

/// Returns the settings of the configuration `text`, as a job reads it.
fn settings(text: &str) -> Result<Settings, Box<dyn Error>> {
    Ok(Config::from_sources(Some(text), &BTreeMap::new())?.resolve(Process::Job)?)
}

/// A CDR that takes the sign-in and holds no template.
async fn empty_cdr() -> MockServer {
    let cdr = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/definition/template/adl1.4"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&cdr)
        .await;
    Mock::given(method("GET"))
        .and(path_regex("^/definition/template/.+/.+"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&cdr)
        .await;
    cdr
}

/// Returns the findings of `report` that something is missing for.
fn missing(report: &Report) -> Vec<&Finding> {
    report
        .findings
        .iter()
        .filter(|finding| finding.verdict == Verdict::Missing)
        .collect()
}

#[tokio::test]
async fn a_configuration_that_names_no_server_says_so() -> Result<(), Box<dyn Error>> {
    let report = check(&settings("")?).await;
    assert!(report.is_complete());
    assert_eq!(1, report.findings.len(), "{report}");
    assert_eq!(
        Some(Verdict::Note),
        report.findings.first().map(|finding| finding.verdict)
    );
    Ok(())
}

#[tokio::test]
async fn a_cdr_that_refuses_the_sign_in_is_missing_and_ends_its_part() -> Result<(), Box<dyn Error>>
{
    let cdr = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&cdr)
        .await;
    let text = format!(
        "[cdr]\nendpoint.url = \"{}/\"\n\n[mappings]\nshipped = [\"hl7v2-laboratory\"]\n",
        cdr.uri()
    );
    let report = check(&settings(&text)?).await;
    assert!(!report.is_complete());
    let [cdr] = missing(&report)[..] else {
        return Err(format!("one part is missing: {report}").into());
    };
    assert_eq!("CDR", cdr.part);
    assert!(cdr.found.contains("403"), "{}", cdr.found);
    assert!(cdr.todo.as_ref().is_some_and(|todo| todo.contains("[cdr]")));
    Ok(())
}

#[tokio::test]
async fn a_template_the_cdr_lacks_is_missing_unless_the_server_may_store_it()
-> Result<(), Box<dyn Error>> {
    let cdr = empty_cdr().await;
    for (store, verdict) in [(false, Verdict::Missing), (true, Verdict::Note)] {
        let text = format!(
            "[cdr]\nendpoint.url = \"{}/\"\n\n[mappings]\nshipped = [\"hl7v2-laboratory\"]\nstore_templates = {store}\n",
            cdr.uri()
        );
        let report = check(&settings(&text)?).await;
        let template = report
            .findings
            .iter()
            .find(|finding| finding.found.contains(LABORATORY))
            .ok_or_else(|| format!("the template is named: {report}"))?;
        assert_eq!(verdict, template.verdict, "{report}");
        assert_eq!(!store, !report.is_complete());
    }
    let written = cdr
        .received_requests()
        .await
        .ok_or("the CDR records its requests")?
        .iter()
        .any(|request| request.method != wiremock::http::Method::GET);
    assert!(!written, "the check writes nothing");
    Ok(())
}

#[test]
fn the_text_counts_what_is_missing_and_says_what_to_do() {
    let report = Report {
        findings: vec![
            Finding {
                part: "CDR",
                verdict: Verdict::Good,
                found: String::from("https://cdr.example.org/ answers, and takes the sign-in"),
                todo: None,
            },
            Finding {
                part: "HL7 v2 senders",
                verdict: Verdict::Missing,
                found: String::from("no sender is named and switched on"),
                todo: Some(String::from("add one")),
            },
        ],
    };
    assert_eq!(
        "ok       CDR: https://cdr.example.org/ answers, and takes the sign-in\n\
         MISSING  HL7 v2 senders: no sender is named and switched on\n         \
         to do: add one\n\
         1 thing is missing.",
        report.to_string()
    );
}

/// `GET /operator/state` names each file so: an operator reads there which
/// shipped set runs.
#[test]
fn a_shipped_file_is_shown_with_its_set() -> Result<(), Box<dyn Error>> {
    let set = Shipped::named("hl7v2-laboratory").ok_or("the set is shipped")?;
    let mappings = set.mappings();
    let shown: Vec<String> = mappings
        .paths()
        .map(|path| ferrobridge_server::operator::snapshot::shown(&[], path))
        .collect();
    assert_ne!(Vec::<String>::new(), shown, "the set holds files");
    for file in &shown {
        assert!(file.starts_with("shipped/hl7v2-laboratory/"), "{file}");
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_index_that_does_not_say_who_has_a_number_is_missing_a_right()
-> Result<(), Box<dyn Error>> {
    let nobody = json!({"resourceType": "OperationOutcome", "issue": [{"severity": "error",
        "code": "not-found", "diagnostics": "sourceIdentifier Patient Identifier not found"}]});
    let found = json!({"resourceType": "Bundle", "type": "searchset", "total": 0, "link": [
        {"relation": "self", "url": "https://pix.example.org/fhir/Patient/_search"}]});
    // What `check` says of an index that answers `status`, without the setting and with it.
    let right = "the right to search patients";
    for (status, setting, todo) in [
        (200, "", None),
        (
            200,
            "offers_patient_search = false\n",
            Some("remove offers_patient_search"),
        ),
        (403, "", Some(right)),
        (403, "offers_patient_search = false\n", Some(right)),
        (404, "", Some("offers_patient_search = false")),
        (405, "", Some("offers_patient_search = false")),
        (501, "", Some("offers_patient_search = false")),
        (404, "offers_patient_search = false\n", None),
    ] {
        let index = MockServer::start().await;
        Mock::given(path(crate::support::PIX_PATH))
            .respond_with(
                ResponseTemplate::new(404)
                    .set_body_raw(nobody.to_string(), "application/fhir+json"),
            )
            .mount(&index)
            .await;
        Mock::given(path(crate::support::PDQ_PATH))
            .respond_with(
                ResponseTemplate::new(status)
                    .set_body_raw(found.to_string(), "application/fhir+json"),
            )
            .mount(&index)
            .await;
        let settings = settings(&format!(
            "[identity_source]\n{setting}endpoint.url = \"{}/pix\"\npseudonym_domain = \"urn:oid:2.999.9\"\nsource_domains = [\"urn:oid:2.999.1\"]\n",
            index.uri()
        ))?;
        let report = check(&settings).await;
        let told = missing(&report);
        let said: Vec<&str> = told
            .iter()
            .filter(|finding| finding.found.contains("who has a number"))
            .filter_map(|finding| finding.todo.as_deref())
            .collect();
        assert_eq!(
            usize::from(todo.is_some()),
            said.len(),
            "{status}: {told:?}"
        );
        assert!(
            todo.is_none_or(|todo| said.iter().all(|said| said.contains(todo))),
            "{status}: {said:?}"
        );
    }
    Ok(())
}
