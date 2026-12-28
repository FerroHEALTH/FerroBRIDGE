// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! PID-3 with more than one number (HL7 v2.5.1 §3.4.2.3): the number of a domain
//! of the source says who the patient is, and one of an authority nobody knows
//! decides nothing, refuses nothing and is told. Every number is invented.

use std::error::Error;

use wiremock::ResponseTemplate;

use super::{CONTROL_ID, PATIENTS, Running, adt_a01, face_settings, oru_r01, segments};
use crate::facade::ehr_body;
use crate::support::PIX_PATH;

/// A second domain of the sender, such as that of a national register.
const REGISTER: &str = "urn:oid:2.999.77";

/// The number of the patient in the domain of the sender.
const OWN: &str = "synthetic-subject-0001^^^&2.999.1&ISO^MR";

/// Sends the ORU^R01 with `numbers` as its PID-3, to a source that names
/// [`PATIENTS`] for a bare number when `is_named` holds, and returns the answer,
/// what the identity source was asked and how much was committed.
async fn sent(numbers: &str, is_named: bool) -> Result<(String, String, usize), Box<dyn Error>> {
    let system = is_named.then_some(PATIENTS);
    answered(&oru_r01(CONTROL_ID), numbers, (system, &[PATIENTS])).await
}

/// Sends `message` with `numbers` as its PID-3, to a source that names `system` for a
/// bare number and `domains` for its patients, and returns what [`sent`] does.
async fn answered(
    message: &[u8],
    numbers: &str,
    (system, domains): (Option<&str>, &[&str]),
) -> Result<(String, String, usize), Box<dyn Error>> {
    let mut lane = face_settings(true);
    lane.source()["patient_domains"] = serde_json::json!(domains);
    if let Some(system) = system {
        lane.source()["patient_number_system"] = serde_json::json!(system);
    }
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    let text = String::from_utf8(message.to_vec())?;
    assert!(text.contains(OWN), "the fixture's PID-3");
    let ack = running
        .send(text.replacen(OWN, numbers, 1).as_bytes())
        .await?;
    let asked = running.requests("POST", PIX_PATH).await.concat();
    let committed = running.contributions().await;
    running.stop().await?;
    Ok((ack, String::from_utf8(asked)?, committed))
}

#[tokio::test]
async fn numbers_of_unknown_authorities_alone_are_refused_and_nobody_is_asked()
-> Result<(), Box<dyn Error>> {
    for (numbers, named) in [
        ("X-7^^^INSURER^HC", ["INSURER"].as_slice()),
        (
            "X-7^^^INSURER^HC~N-8^^^REGISTER^NI",
            ["INSURER", "REGISTER"].as_slice(),
        ),
        ("X-7^^^INSURER^HC~X-8", ["INSURER"].as_slice()),
    ] {
        let (ack, asked, committed) = sent(numbers, false).await?;
        let refused = vec![format!("MSA|AE|{CONTROL_ID}")];
        assert_eq!(refused, segments(&ack, "MSA"), "{numbers}: {ack}");
        for authority in named {
            assert!(ack.contains(*authority), "{authority} is named: {ack}");
        }
        assert!(ack.contains("patient_domains"), "what to set: {ack}");
        assert!(!ack.contains("X-7"), "no number is repeated: {ack}");
        assert_eq!("", asked, "{numbers}");
        assert_eq!(0, committed, "{numbers}");
    }
    Ok(())
}

// NOTE: HL7 v2.5 §2.A.33: a name and a universal id in one HD are of one entity.
#[tokio::test]
async fn an_authority_with_a_name_and_an_oid_is_the_one_of_its_oid() -> Result<(), Box<dyn Error>> {
    // `NORTHHOSP` is registered for another system than the OID, `NOWHERE` for none, and
    // `NORTH` for the OID itself.
    for (name, is_told) in [("NOWHERE", false), ("NORTH", false), ("NORTHHOSP", true)] {
        let numbers = format!("synthetic-subject-0001^^^{name}&2.999.1&ISO^MR");
        let (ack, asked, committed) = sent(&numbers, false).await?;
        let taken = vec![format!("MSA|AA|{CONTROL_ID}")];
        assert_eq!(taken, segments(&ack, "MSA"), "{name}: {ack}");
        let warned = segments(&ack, "ERR")
            .iter()
            .any(|error| error.starts_with("ERR||PID^1^3") && error.contains("|W|"));
        assert_eq!(is_told, warned, "{name}: {ack}");
        assert!(asked.contains(PATIENTS), "{name}: {asked}");
        assert!(!asked.contains(crate::support::PATIENT_SYSTEM), "{asked}");
        assert_eq!(1, committed, "{name}");
    }
    Ok(())
}

/// The name is of the domain of the source, and nobody registered the OID beside it: it
/// is the hospital itself, or another one of that name. Until a person says which, the
/// sender keeps the message, and no number of a second domain says who the patient is.
#[tokio::test]
async fn a_registered_name_with_an_unregistered_oid_is_ar_and_says_what_to_add()
-> Result<(), Box<dyn Error>> {
    let alone = "10234^^^NORTH&2.999.66&ISO^MR";
    let first = format!("{alone}~N-8^^^&2.999.77&ISO^NI");
    let second = format!("N-8^^^&2.999.77&ISO^NI~{alone}");
    // The name alone is of the hospital, and still not what the OID says.
    let named = format!("{alone}~10235^^^NORTH^MR");
    let domains = [PATIENTS, REGISTER];
    for message in [oru_r01(CONTROL_ID), adt_a01(CONTROL_ID)] {
        for (numbers, domains) in [
            (alone, &domains[..1]),
            (first.as_str(), &domains[..]),
            (second.as_str(), &domains[..]),
            (named.as_str(), &domains[..1]),
        ] {
            let (ack, asked, committed) = answered(&message, numbers, (None, domains)).await?;
            let refused = vec![format!("MSA|AR|{CONTROL_ID}")];
            assert_eq!(refused, segments(&ack, "MSA"), "{numbers}: {ack}");
            let errors = segments(&ack, "ERR");
            let [error] = errors.as_slice() else {
                return Err(format!("{numbers}: one ERR, got {ack}").into());
            };
            for said in [
                "ERR||PID^1^3",
                "assigning authority NORTH with the universal id 2.999.66",
                PATIENTS,
                "uniqueId of the type oid with the value 2.999.66",
                "Do not add urn:oid:2.999.66 to the patient_domains",
            ] {
                assert!(error.contains(said), "{said}: {error}");
            }
            assert!(!ack.contains("10234"), "no number is repeated: {ack}");
            assert_eq!("", asked, "{numbers}");
            assert_eq!(0, committed, "{numbers}");
        }
    }
    Ok(())
}

/// The OID is one the source names for its patients, so the name beside it is told alone.
#[tokio::test]
async fn an_oid_in_the_domains_of_the_source_decides_beside_the_name_of_another_domain()
-> Result<(), Box<dyn Error>> {
    let numbers = "synthetic-subject-0001^^^NORTH&2.999.77&ISO^NI";
    let domains = [PATIENTS, REGISTER];
    let message = oru_r01(CONTROL_ID);
    let (ack, asked, _) = answered(&message, numbers, (None, &domains)).await?;
    let taken = vec![format!("MSA|AA|{CONTROL_ID}")];
    assert_eq!(taken, segments(&ack, "MSA"), "{ack}");
    let warned = segments(&ack, "ERR");
    assert!(warned.iter().any(|error| error.contains("|W|")), "{ack}");
    assert!(asked.contains(REGISTER), "{asked}");
    Ok(())
}

/// Two hospitals send through one source, each with a domain of its own, and the second
/// one leaves the type of its OID out or wrong: its patient 10 is not the 10 of the first.
#[tokio::test]
async fn a_name_never_decides_against_an_untyped_id_that_is_a_domain_of_the_source()
-> Result<(), Box<dyn Error>> {
    const UUID: &str = "0b6a3f9e-0000-4000-8000-000000000001";
    let by_uuid = format!("urn:uuid:{UUID}");
    let domains = [PATIENTS, REGISTER, by_uuid.as_str()];
    let guid = format!("{UUID}&GUID");
    for message in [oru_r01(CONTROL_ID), adt_a01(CONTROL_ID)] {
        for id in ["2.999.77", "2.999.77&L", "2.999.77&iso", guid.as_str()] {
            for beside in ["", "~10^^^&2.999.1&ISO^MR"] {
                let numbers = format!("10^^^NORTH&{id}^MR{beside}");
                let (ack, asked, committed) =
                    answered(&message, &numbers, (None, &domains)).await?;
                let refused = vec![format!("MSA|AE|{CONTROL_ID}")];
                assert_eq!(refused, segments(&ack, "MSA"), "{numbers}: {ack}");
                let errors = segments(&ack, "ERR");
                let is_told = |error: &&str| {
                    error.starts_with("ERR||PID^1^3^1|") && error.contains("send ISO")
                };
                assert!(errors.iter().any(is_told), "{numbers}: {ack}");
                assert_eq!("", asked, "{numbers}");
                assert_eq!(0, committed, "{numbers}");
            }
        }
    }
    Ok(())
}

/// The UUID domain of a third sender behind the source.
const BY_UUID: &str = "urn:uuid:0b6a3f9e-0000-4000-8000-000000000001";

/// Each spelling of an id that is a domain of the source, beside the name of another
/// domain: the patient 10 of the hospital of that name stays untouched.
#[tokio::test]
async fn a_name_never_decides_against_another_spelling_of_a_domain_of_the_source()
-> Result<(), Box<dyn Error>> {
    let domains = [PATIENTS, REGISTER, BY_UUID];
    let mut wrong = Vec::new();
    for id in [
        "urn:oid:2.999.77&URI",
        "urn:oid:2.999.77&ISO",
        "urn:oid:2.999.77",
        "URN:OID:2.999.77&URI",
        "2.999.77&UUID",
        // HL7 v2.5.1 §2.A.1.74: a string has "trailing blanks optional".
        "2.999.77 &",
        "2.999.77 &L",
        "urn:oid:2.999.77 &URI",
        "urn:uuid:0b6a3f9e-0000-4000-8000-000000000001&URI",
        "urn:uuid:0B6A3F9E-0000-4000-8000-000000000001&UUID",
        "0B6A3F9E-0000-4000-8000-000000000001&GUID",
        "0B6A3F9E-0000-4000-8000-000000000001",
    ] {
        let numbers = format!("10^^^NORTH&{id}^MR~11^^^&2.999.1&ISO^MR");
        let message = oru_r01(CONTROL_ID);
        let (ack, asked, committed) = answered(&message, &numbers, (None, &domains)).await?;
        let is_refused = segments(&ack, "MSA") == [format!("MSA|AE|{CONTROL_ID}")];
        let is_told = segments(&ack, "ERR")
            .iter()
            .any(|error| error.starts_with("ERR||PID^1^3^1|") && error.contains("send ISO"));
        if !(is_refused && is_told && asked.is_empty() && committed == 0) {
            wrong.push(format!(
                "{id}: committed {committed}, asked {asked:?}: {ack}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

/// The id is the domain, whatever its type says, when no name is of another one. A UUID
/// of its own type decides beside a name in capitals as in small letters.
#[tokio::test]
async fn an_id_that_spells_a_domain_of_the_source_is_read_as_that_domain()
-> Result<(), Box<dyn Error>> {
    let domains = [PATIENTS, REGISTER, BY_UUID];
    let mut wrong = Vec::new();
    for (authority, domain, is_warned) in [
        ("&urn:oid:2.999.77&URI", REGISTER, false),
        ("&urn:oid:2.999.77&ISO", REGISTER, false),
        ("&2.999.77 &ISO", REGISTER, false),
        ("NORTH&2.999.77 &ISO", REGISTER, true),
        ("NOWHERE&urn:oid:2.999.77&URI", REGISTER, false),
        ("NORTH&urn:oid:2.999.1&URI", PATIENTS, false),
        ("NORTH&urn:oid:2.999.1&ISO", PATIENTS, false),
        ("&0B6A3F9E-0000-4000-8000-000000000001&UUID", BY_UUID, false),
        (
            "NORTH&0B6A3F9E-0000-4000-8000-000000000001&UUID",
            BY_UUID,
            true,
        ),
        (
            "NORTH&0b6a3f9e-0000-4000-8000-000000000001&UUID",
            BY_UUID,
            true,
        ),
    ] {
        let numbers = format!("synthetic-subject-0001^^^{authority}^MR");
        let message = oru_r01(CONTROL_ID);
        let (ack, asked, committed) = answered(&message, &numbers, (None, &domains)).await?;
        let is_taken = segments(&ack, "MSA") == [format!("MSA|AA|{CONTROL_ID}")];
        let warned = segments(&ack, "ERR")
            .iter()
            .any(|error| error.starts_with("ERR||PID^1^3"));
        let in_domains: Vec<&str> = domains
            .into_iter()
            .filter(|one| asked.contains(*one))
            .collect();
        if !(is_taken && warned == is_warned && in_domains == [domain] && committed == 1) {
            wrong.push(format!(
                "{authority}: committed {committed}, asked in {in_domains:?}: {ack}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

/// HL7 v2.5.1 §2.A.1.74: a string has "trailing blanks optional". What stands before a
/// number is part of it.
#[tokio::test]
async fn the_blanks_behind_a_number_say_nothing_and_those_before_it_do()
-> Result<(), Box<dyn Error>> {
    let visit = String::from_utf8(adt_a01(CONTROL_ID))?;
    let visit = visit.replace("ADT^A01^ADT_A01", "ADT^A02^ADT_A02");
    let messages = [oru_r01(CONTROL_ID), adt_a01(CONTROL_ID), visit.into_bytes()];
    for message in &messages {
        for (number, asked_for) in [
            ("10  ^^^&2.999.1&ISO^MR", "|10\""),
            ("10  ", "|10\""),
            ("010 ^^^&2.999.1&ISO^MR", "|010\""),
            (" 10 ^^^&2.999.1&ISO^MR", "| 10\""),
        ] {
            let (ack, asked, _) = answered(message, number, (Some(PATIENTS), &[PATIENTS])).await?;
            assert!(asked.contains(asked_for), "{number:?}: {asked}: {ack}");
        }
        let (ack, asked, committed) =
            answered(message, "  ^^^&2.999.1&ISO^MR", (None, &[PATIENTS])).await?;
        assert!(!segments(&ack, "MSA").concat().contains("|AA|"), "{ack}");
        assert_eq!(("", 0), (asked.as_str(), committed), "blanks name nobody");
    }
    Ok(())
}

// NOTE: HL7 v2.5.1 §3.3.6: the MRG of an A06 is there for the account and the visit.
#[tokio::test]
async fn a_prior_patient_number_in_an_a06_is_told_not_to_be_merged() -> Result<(), Box<dyn Error>> {
    let message = String::from_utf8(adt_a01(CONTROL_ID))?
        .replace("ADT^A01^ADT_A01", "ADT^A06^ADT_A06")
        .replace("PV1|1|", "MRG|X-9^^^&2.999.1&ISO^MR\rPV1|1|");
    let (ack, asked, _) = answered(message.as_bytes(), OWN, (None, &[PATIENTS])).await?;
    let taken = vec![format!("MSA|AA|{CONTROL_ID}")];
    assert_eq!(taken, segments(&ack, "MSA"), "{ack}");
    let errors = segments(&ack, "ERR");
    let is_told = |error: &&str| error.starts_with("ERR||MRG^1^1^1|") && error.contains("|W|");
    assert!(errors.iter().any(is_told), "{ack}");
    assert!(!asked.contains("X-9"), "{asked}");
    Ok(())
}

// NOTE: HL7 table 0301 names an OID `ISO`; any other type leaves HD.2 without a system.
#[tokio::test]
async fn an_oid_of_a_wrong_or_empty_type_is_told_beside_the_name_that_decides()
-> Result<(), Box<dyn Error>> {
    let mut wrong = Vec::new();
    for (id, is_told) in [
        ("2.999.66&iso", true),
        ("2.999.66&L", true),
        ("2.999.66", true),
        // The name is registered for the OID itself, which still lacks its type.
        ("2.999.1", true),
        ("2.999.1 &L", true),
        ("north.example.org&DNS", false),
    ] {
        let numbers = format!("synthetic-subject-0001^^^NORTH&{id}^MR");
        let (ack, asked, committed) = sent(&numbers, false).await?;
        let is_taken = segments(&ack, "MSA") == [format!("MSA|AA|{CONTROL_ID}")];
        let warned = segments(&ack, "ERR").iter().any(|error| {
            error.starts_with("ERR||PID^1^3^1|") && error.contains("|W|") && error.contains("ISO")
        });
        if !(is_taken && warned == is_told && asked.contains(PATIENTS) && committed == 1) {
            wrong.push(format!(
                "{id}: committed {committed}, asked {asked:?}: {ack}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

/// A number of an insurer can be of a whole family, so no warning asks for it without
/// saying so.
#[tokio::test]
async fn a_warning_asks_for_a_domain_of_one_person_for_each_number_alone()
-> Result<(), Box<dyn Error>> {
    let numbers = format!("{OWN}~X-7^^^INSURER^HC~X-8^^^NORTHHOSP^MR");
    let message = adt_a01(CONTROL_ID);
    let (ack, _, _) = answered(&message, &numbers, (None, &[PATIENTS])).await?;
    let asides: Vec<&str> = segments(&ack, "ERR")
        .into_iter()
        .filter(|error| error.contains("patient_domains"))
        .collect();
    assert_eq!(2, asides.len(), "one of each kind: {ack}");
    for aside in asides {
        assert!(aside.contains("of one person alone"), "{aside}");
    }
    Ok(())
}

/// The insurer's number reads as a number of the hospital, and is of nobody there.
#[tokio::test]
async fn a_number_of_an_unknown_authority_never_takes_the_domain_of_a_bare_one()
-> Result<(), Box<dyn Error>> {
    let (ack, asked, committed) = sent("10234^^^INSURER^HC", true).await?;
    let refused = vec![format!("MSA|AE|{CONTROL_ID}")];
    assert_eq!(refused, segments(&ack, "MSA"), "{ack}");
    assert_eq!("", asked, "nobody is asked for it");
    assert_eq!(0, committed);
    Ok(())
}

#[tokio::test]
async fn the_number_of_the_source_decides_and_the_other_is_told() -> Result<(), Box<dyn Error>> {
    for (numbers, place, is_named) in [
        (format!("X-7^^^INSURER^HC~{OWN}"), 1, false),
        (format!("{OWN}~X-7^^^INSURER^HC"), 2, false),
        (format!("X-7~{OWN}"), 1, false),
        (format!("X-7~{OWN}"), 1, true),
    ] {
        let (ack, asked, committed) = sent(&numbers, is_named).await?;
        let taken = vec![format!("MSA|AA|{CONTROL_ID}")];
        assert_eq!(taken, segments(&ack, "MSA"), "{numbers}: {ack}");
        let at = format!("ERR||PID^1^3^{place}|");
        let told = segments(&ack, "ERR")
            .into_iter()
            .filter(|error| error.starts_with(&at) && error.contains("|W|"))
            .count();
        assert_eq!(1, told, "{numbers}: {ack}");
        assert!(!ack.contains("X-7"), "no number is repeated: {ack}");
        assert!(asked.contains("synthetic-subject-0001"), "{asked}");
        assert!(!asked.contains("X-7"), "it is asked of nobody: {asked}");
        assert_eq!(1, committed, "{numbers}");
    }
    Ok(())
}
