// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An entry the condition of its context does not admit is no resource: a
//! search leaves it out and says so, and a read answers `404`, where neither
//! fails the request (FHIRconnect 1.0.0 `basics/Conditions.adoc`, §Conditions
//! in the preprocessor).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use http::StatusCode;
use serde_json::Value;
use serde_json::json;

use super::super::super::VERSION_ONE;
use super::super::super::stub::mount_read;
use super::super::SUBJECT;
use super::super::get;
use super::super::matches;
use super::super::mount_rows;
use super::super::rows_mock;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::group_named;

/// Gives every coded value of `value` whose code is `from` the code `to`, and
/// returns how many it changed.
fn recoded(value: &mut Value, from: &str, to: &str) -> usize {
    match value {
        Value::Object(members) => {
            if members.get("code_string") == Some(&Value::String(from.to_owned())) {
                members.insert("code_string".to_owned(), to.into());
                return 1;
            }
            members
                .values_mut()
                .map(|member| recoded(member, from, to))
                .sum()
        }
        Value::Array(items) => items.iter_mut().map(|item| recoded(item, from, to)).sum(),
        _ => 0,
    }
}

#[tokio::test]
async fn an_entry_its_context_does_not_admit_fails_no_search_and_no_read()
-> Result<(), Box<dyn Error>> {
    // ACTION.medication.v1: at0003 is no step at which a dose is given or withheld;
    // EVALUATION.advance_care_directive.v2: at0045 is the status "Absent".
    for (name, scope, admitted, other) in [
        ("EHDSImmunisation", "", "at0006", "at0003"),
        ("EHDSMedicationAdministration", "", "at0006", "at0003"),
        ("EHDSAdvanceDirective", "&scope=adr", "at0044", "at0045"),
    ] {
        let harness = annex_x().await?;
        let group = group_named(name)?;
        let kind = group.resource_type;
        let search = format!("{kind}?patient={SUBJECT}{scope}&_total=accurate");
        let stored = composition_of(&harness, &group);
        rows_mock(&[entry_row(&stored, group.archetype)?])
            .up_to_n_times(1)
            .mount(&harness.cdr)
            .await;
        let (status, body) = get(&harness, &search).await?;
        assert_eq!(StatusCode::OK, status, "{name}: {body}");
        let id = matches(&body)
            .first()
            .and_then(|found| found["resource"]["id"].as_str())
            .map(str::to_owned)
            .ok_or_else(|| format!("{name}: one is given: {body}"))?;

        let mut changed = stored;
        assert_eq!(
            1,
            recoded(&mut changed, admitted, other),
            "{name}: {changed}"
        );
        mount_rows(&harness.cdr, &[entry_row(&changed, group.archetype)?]).await;
        mount_read(&harness.cdr, VERSION_ONE, &changed).await;
        let (status, body) = get(&harness, &search).await?;
        assert_eq!(StatusCode::OK, status, "{name}: {body}");
        assert_eq!(json!(0), body["total"], "{name}: {body}");
        assert!(matches(&body).is_empty(), "{name}: {body}");
        assert!(
            body.to_string().contains("\"suppressed\""),
            "{name} says what it left out: {body}"
        );
        let told = body["entry"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| entry["resource"]["issue"].as_array())
            .flatten()
            .find(|issue| issue["code"] == "suppressed")
            .ok_or_else(|| format!("{name}: {body}"))?;
        let by_step = kind != "Consent";
        assert_eq!(by_step, told["severity"] == "warning", "{name}: {told}");
        assert_eq!(
            by_step,
            told["diagnostics"].as_str().is_some_and(|said| {
                said.starts_with("the record holds 1 matching entries at another step")
                    && said.contains("a dose that was deferred or suspended")
            }),
            "{name}: {told}"
        );
        let (status, body) = get(&harness, &format!("{kind}/{id}")).await?;
        assert_eq!(StatusCode::NOT_FOUND, status, "{name}: {body}");
    }
    Ok(())
}
