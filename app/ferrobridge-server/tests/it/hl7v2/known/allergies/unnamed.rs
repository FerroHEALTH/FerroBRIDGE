// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An allergy of a message that names nobody who recorded it: the system that sent it
//! fills the place of its author, and nobody is made up (#3575). HL7 v2.5.1 §3.4.6 gives
//! an AL1 no field for a person. Every message here is invented.

use std::error::Error;

use openehr_mapping_core::composition::filled::Stated;
use serde_json::Value;

use super::super::{send, stored};
use super::kept_out::{ALLERGY, PEANUT, PENICILLIN, admission, last, refuse, start};
use super::{NUMBERED, PATIENT, adt};

/// What the sender is told of an allergy that names nobody.
const TOLD: &str = "nobody is named who recorded the allergies";

/// Returns the compositions of `contribution`.
fn compositions(contribution: &Value) -> Vec<&Value> {
    let versions = contribution["versions"].as_array();
    let versions = versions.into_iter().flatten();
    versions.map(|version| &version["data"]).collect()
}

#[tokio::test]
async fn an_allergy_that_names_nobody_has_the_author_of_its_visit() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start(None).await?;
    let (code, errors) = send(&running, &admission("M-1", &[PENICILLIN])).await?;
    assert_eq!("AA", code, "{errors:?}");
    let told = errors.iter().filter(|one| one.contains(TOLD));
    let told: Vec<&String> = told.collect();
    let [warning] = told.as_slice() else {
        return Err(format!("one warning for the message: {errors:?}").into());
    };
    assert!(
        warning.contains("EVN^1^5") && warning.contains("|W|"),
        "{warning}"
    );
    let contribution = last(&running).await?;
    let both = compositions(&contribution);
    assert_eq!(2, both.len(), "the visit and the allergy: {contribution}");
    for composition in both {
        assert_eq!(
            Some("LAB"),
            composition["composer"]["name"].as_str(),
            "MSH-3: {composition}"
        );
        assert!(
            Stated::of(composition).value().get("composer").is_none(),
            "nobody is shown as its author: {composition}"
        );
    }
    running.stop().await
}

#[tokio::test]
async fn an_allergy_with_an_operator_has_that_person_and_no_warning() -> Result<(), Box<dyn Error>>
{
    let (running, _names) = start(None).await?;
    let named = "EVN||20261204100000+0100|||OP-1^Synthetic^Olga^^^^^^NORTH";
    let message = admission("M-1", &[PENICILLIN]).replace("EVN||20261204100000+0100", named);
    assert!(message.contains(named), "{message}");
    let (code, errors) = send(&running, &message).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert!(!errors.iter().any(|one| one.contains(TOLD)), "{errors:?}");
    let contribution = last(&running).await?;
    let allergy = compositions(&contribution)
        .into_iter()
        .find(|one| one.to_string().contains(ALLERGY));
    let composer = allergy.ok_or("the allergy")?["composer"].to_string();
    assert!(composer.contains("OP-1"), "{composer}");
    running.stop().await
}

#[tokio::test]
async fn a_list_that_repeats_an_allergy_is_not_warned_of_it() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start(None).await?;
    for (control, hour, is_told) in [("M-1", 10, true), ("M-2", 11, false)] {
        let list = adt((control, hour, PATIENT), &[PENICILLIN]);
        let (code, errors) = send(&running, &list).await?;
        assert_eq!("AA", code, "{control}: {errors:?}");
        let told = errors.iter().any(|one| one.contains(TOLD));
        assert_eq!(is_told, told, "{control}: {errors:?}");
    }
    let both = adt(("M-3", 12, PATIENT), &[PENICILLIN, PEANUT]);
    let (_, errors) = send(&running, &both).await?;
    assert!(
        errors.iter().any(|one| one.contains(TOLD)),
        "the new one: {errors:?}"
    );
    running.stop().await
}

/// A CDR without a grant for what a system registers answers `403`.
#[tokio::test]
async fn allergies_alone_that_the_cdr_may_not_take_are_an_ae_with_the_settings()
-> Result<(), Box<dyn Error>> {
    let (running, _names) = start(None).await?;
    refuse(&running, 403, ALLERGY).await;
    let (code, errors) = send(&running, &adt(("M-1", 10, PATIENT), &[NUMBERED])).await?;
    assert_eq!("AE", code, "a sender does not repeat an AE: {errors:?}");
    let first = errors.first().ok_or("an error")?;
    for part in ["EVN^1^5", "commit_composition", "device_identifier_issuer"] {
        assert!(first.contains(part), "{part}: {errors:?}");
    }
    running.stop().await
}

#[tokio::test]
async fn a_visit_stands_when_the_cdr_asks_who_recorded_the_allergy() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start(None).await?;
    refuse(&running, 422, ALLERGY).await;
    let (code, errors) = send(&running, &admission("M-1", &[PENICILLIN])).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert!(
        (errors.iter())
            .any(|one| one.contains("EVN-5") && one.contains("device_identifier_issuer")),
        "the answer says what the allergy lacks: {errors:?}"
    );
    assert!(
        !errors.iter().any(|one| one.contains(TOLD)),
        "nothing is said of an allergy that is not stored: {errors:?}"
    );
    assert_eq!(vec![2, 1], stored(&running).await?, "the visit goes alone");
    running.stop().await
}
