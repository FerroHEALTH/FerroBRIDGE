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

/// A sender that fills PV1-44 in every message, as HL7 means it: the time of admission
/// (#3247).
#[tokio::test]
async fn an_admission_time_that_is_repeated_moves_no_start_and_stays_in_the_segment()
-> Result<(), Box<dyn Error>> {
    // The A04 arrives first, or after the A06.
    for order in [["A04", "A06"], ["A06", "A04"]] {
        let Some(hospital) = Hospital::open().await? else {
            return Ok(());
        };
        let sent = |event: &'static str| match event {
            "A04" => ("ADT-1", "0900", "ED-1", ""),
            "A06" => ("ADT-2", "1000", "WARD-1", "202609251000+0200"),
            "A02" => ("ADT-3", "1100", "WARD-2", "202609251000+0200"),
            _ => ("ADT-4", "1130", "WARD-2", "202609251000+0200"),
        };
        for (place, event) in order.into_iter().chain(["A02", "A08"]).enumerate() {
            let (control, recorded, ward, admitted) = sent(event);
            let answer = hospital
                .send(Adt {
                    event,
                    control,
                    recorded,
                    place: ward,
                    admitted,
                    ..ADMITTED
                })
                .await?;
            accepted(&answer);
            let is_told =
                (answer.1.split('\r')).any(|err| err.contains("PV1^1^44") && err.contains("|W|"));
            let is_start = place == 0 || event == "A04";
            assert_eq!(!is_start, is_told, "{order:?} {event}: {}", answer.1);
        }
        let encounter = hospital.encounter().await?;
        let start = encounter["period"]["start"].as_str().ok_or("a start")?;
        assert!(
            start.starts_with("2026-09-25T09:00"),
            "{order:?}: {encounter}"
        );
        let (_, composition) = hospital.visit().await?;
        let kept = composition["feeder_audit"]["original_content"]["value"].to_string();
        assert!(kept.contains("202609251000+0200"), "{composition}");
        let listed = hospital.listed("visit-start-kept").await?;
        assert!(listed.is_empty(), "nothing to do about it: {listed:?}");
        hospital.serving.stop().await?;
    }
    Ok(())
}

/// The admission opens a new account (PID-18) for the visit it already is (#3247).
#[tokio::test]
async fn an_admission_under_a_new_account_is_taken_and_its_cancel_leaves_the_arrival()
-> Result<(), Box<dyn Error>> {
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
    let admitted = step("A06", "ADT-2", "1000", "WARD-1").written();
    let patient = format!("{}^^^&2.999.1&ISO^MR", ADMITTED.patient);
    let merged = format!("|M||||||||||ACC-1\rMRG|{patient}||ACC-0\rPV1|");
    let admitted = admitted.replace("|M\rPV1|", &merged);
    assert!(admitted.contains("MRG|"), "the message has its MRG");
    let released = admitted
        .replace("ADT^A06^", "ADT^A07^")
        .replace("|ADT-2|", "|ADT-0|");
    let (code, ack) = hospital.answered(released.as_bytes(), "ADT-0").await?;
    assert_eq!("AE", code, "nobody knows when the visit began: {ack}");
    assert!(ack.contains("(MRG-3)"), "for its account: {ack}");
    let opened = hospital.answered(admitted.as_bytes(), "ADT-2").await?;
    accepted(&opened);
    let is_told = |err: &str| err.contains("MRG^1^3") && err.contains("send an A03");
    assert!(opened.1.split('\r').any(is_told), "{}", opened.1);
    accepted(&hospital.send(step("A04", "ADT-1", "0900", "ED-1")).await?);
    let again = admitted.replace("|ADT-2|", "|ADT-3|");
    accepted(&hospital.answered(again.as_bytes(), "ADT-3").await?);
    let (_, composition) = hospital.visit().await?;
    assert_eq!(
        Some("WARD-1"),
        composition["context"]["location"].as_str(),
        "{composition}"
    );

    let cancel = step("A11", "ADT-4", "1030", "ED-1");
    let (code, ack) = hospital.send(cancel).await?;
    assert_eq!("AE", code, "{ack}");
    assert!(ack.contains("send an A07"), "the sender is told how: {ack}");
    let stands = hospital.visit().await?;
    assert_eq!(composition, stands.1, "the arrival is not withdrawn");
    hospital.serving.stop().await
}

/// The visit of one patient stands in the record of another, and the merge was undone.
#[tokio::test]
async fn a_visit_waits_after_an_undone_merge() -> Result<(), Box<dyn Error>> {
    const OTHER: &str = "synthetic-subject-0002";
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    let index = &hospital.answering.0;
    let merge = crate::support::merged(index, (OTHER, ADMITTED.patient)).await;
    accepted(&hospital.send(ADMITTED).await?);
    drop(merge);
    let stands = hospital.visit().await?;
    for (event, patient, control) in [
        ("A03", ADMITTED.patient, "ADT-2"),
        ("A03", OTHER, "ADT-3"),
        ("A11", ADMITTED.patient, "ADT-4"),
        ("A11", OTHER, "ADT-5"),
    ] {
        let (code, ack) = hospital
            .send(Adt {
                event,
                control,
                recorded: "1200",
                patient,
                ..ADMITTED
            })
            .await?;
        assert_eq!("AR", code, "{event} of {patient}: {ack}");
        assert!(ack.contains("separated again"), "{ack}");
        assert_eq!(stands, hospital.visit().await?, "{event} of {patient}");
    }
    hospital.serving.stop().await
}

/// The number a visit came in under was given to the next patient. Neither a message about that
/// one nor one about the first patient, who has another number now, changes the visit, and the
/// sender goes on.
#[tokio::test]
async fn a_visit_whose_number_is_another_patients_now_is_looked_at_by_a_person()
-> Result<(), Box<dyn Error>> {
    const FIRST: &str = "synthetic-subject-0003";
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    let index = &hospital.answering.0;
    let had = crate::support::first_had(index, (ADMITTED.patient, FIRST)).await;
    accepted(&hospital.send(ADMITTED).await?);
    drop(had);
    let stands = hospital.visit().await?;
    for (event, patient, control) in [
        ("A03", ADMITTED.patient, "ADT-2"),
        ("A03", FIRST, "ADT-3"),
        ("A11", ADMITTED.patient, "ADT-4"),
        ("A11", FIRST, "ADT-5"),
    ] {
        let (code, ack) = hospital
            .send(Adt {
                event,
                control,
                recorded: "1200",
                patient,
                ..ADMITTED
            })
            .await?;
        assert_eq!("AE", code, "{event} of {patient}: {ack}");
        assert!(ack.contains("another patient's now"), "{ack}");
        assert!(!ack.contains("separated"), "nobody was: {ack}");
        assert_eq!(stands, hospital.visit().await?, "{event} of {patient}");
        let listed: Vec<(String, String)> = sqlx::query_as(
            "SELECT reason_code, reason FROM failure WHERE lane = 'hl7v2' AND record = $1 \
             AND state NOT IN ('resolved', 'dismissed')",
        )
        .bind(control)
        .fetch_all(hospital.queue.pool())
        .await?;
        let [(reason_code, reason)] = listed.as_slice() else {
            return Err(format!("one entry of {control}: {listed:?}").into());
        };
        assert_eq!("number-of-another-patient-now", reason_code);
        assert!(reason.contains("Look whose the visit"), "{reason}");
    }
    hospital.serving.stop().await
}
