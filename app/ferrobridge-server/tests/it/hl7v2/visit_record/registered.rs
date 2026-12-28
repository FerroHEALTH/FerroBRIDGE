// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A visit nobody is named for, whose composer is the system that sent it, and a visit
//! of the emergency department that becomes an admission.

use std::error::Error;

use openehr_mapping_core::composition::filled::Stated;

use super::{ADMITTED, Adt, Hospital, accepted};

#[tokio::test]
async fn a_visit_that_names_no_clinician_is_registered_by_its_system() -> Result<(), Box<dyn Error>>
{
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    accepted(&hospital.send(ADMITTED).await?);
    let (_, composition) = hospital.visit().await?;
    assert_eq!(
        Some("ADT"),
        composition["composer"]["name"].as_str(),
        "MSH-3 registered the visit: {composition}"
    );
    assert!(
        Stated::of(&composition).value().get("composer").is_none(),
        "nobody is shown as its author: {composition}"
    );
    hospital.serving.stop().await
}

#[tokio::test]
async fn an_emergency_patient_who_is_admitted_stays_one_visit() -> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    let step = |event, control, recorded, place| Adt {
        event,
        control,
        recorded,
        place,
        admitted: "",
        ..ADMITTED
    };
    let arrived = step("A04", "ADT-1", "0900", "ED-1").written();
    let arrived = arrived.replace("PV1|1|I|", "PV1|1|E|");
    accepted(&hospital.answered(arrived.as_bytes(), "ADT-1").await?);
    accepted(
        &hospital
            .send(step("A06", "ADT-2", "1000", "WARD-1"))
            .await?,
    );
    let encounter = hospital.encounter().await?;
    let class = encounter["class"]["code"].as_str();
    assert!(
        [Some("IMP"), Some("I")].contains(&class),
        "an inpatient: {encounter}"
    );
    accepted(
        &hospital
            .send(step("A02", "ADT-3", "1100", "WARD-2"))
            .await?,
    );
    accepted(
        &hospital
            .send(step("A03", "ADT-4", "1200", "WARD-2"))
            .await?,
    );
    assert_eq!(1, hospital.compositions().await?.len(), "one composition");
    let encounter = hospital.encounter().await?;
    let start = encounter["period"]["start"].as_str().ok_or("a start")?;
    assert!(start.starts_with("2026-09-25T09:00"), "{encounter}");
    assert_eq!(
        Some("finished"),
        encounter["status"].as_str(),
        "{encounter}"
    );
    hospital.serving.stop().await
}
