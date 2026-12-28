// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which two numbers an A40 merges when its patient has more than one: two of one
//! authority in the domains of the source, and never those of two authorities. Every
//! number is invented.

use std::error::Error;

use ferrobridge_hl7v2::parse::Message;
use ferrobridge_server::hl7v2::intake::{
    Trigger, Unidentified, events, prior_beside_a_visit, unmerged,
};
use fhir_types::codec::Value;

use super::intake::{SYSTEM, domains, key, message, numbered};

/// Returns an A40 whose PID-3 is `numbers` and whose MRG-1 is `priors`.
fn merge(numbers: &str, priors: &str) -> Message {
    merge_of(&format!("|{numbers}|"), priors)
}

/// Returns an A40 whose PID-2, PID-3 and PID-4 are `numbers` and whose MRG-1 is `priors`.
fn merge_of(numbers: &str, priors: &str) -> Message {
    message(&[
        "MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTH|20260925090000+0200||ADT^A40^ADT_A39|MSG-A40|P|2.5.1",
        "EVN||20260925085900+0200",
        &format!("PID|1|{numbers}|Doe^Anna^^^^^L||19920304|F"),
        &format!("MRG|{priors}"),
    ])
}

/// The number of an insurer beside the one of the hospital, in PID-3, in MRG-1 and in
/// both, at any place, merges the two numbers of the hospital and no other.
#[test]
fn a_merge_pairs_the_numbers_of_the_domain_of_its_source() -> Result<(), Box<dyn Error>> {
    let own = numbered(&[(SYSTEM, "PAT-0003")]);
    for (numbers, priors, beside) in [
        // One authority, with and without its name.
        (
            "PAT-0003^^^NORTHHOSP&2.999.1&ISO",
            "PAT-0001^^^&2.999.1&ISO",
            0,
        ),
        (
            "X-7^^^INSURER~PAT-0003^^^NORTHHOSP",
            "PAT-0001^^^NORTHHOSP",
            0,
        ),
        (
            "PAT-0003^^^NORTHHOSP",
            "X-6^^^INSURER~PAT-0001^^^NORTHHOSP",
            1,
        ),
        (
            "X-7^^^INSURER~PAT-0003^^^NORTHHOSP",
            "X-6^^^INSURER~PAT-0001^^^NORTHHOSP",
            1,
        ),
    ] {
        let merge = merge(numbers, priors);
        let stored = events(&merge, &own, (Trigger::Merge, &domains()), &key(1))?;
        let [statement] = stored.as_slice() else {
            return Err(format!("one event, got {stored:?}").into());
        };
        assert_eq!(
            (SYSTEM, "PAT-0001"),
            (statement.tenant.as_str(), statement.event.entity.as_str()),
            "{numbers} {priors}"
        );
        assert_eq!(beside, unmerged(&merge, &own, &domains()).len(), "{priors}");
    }
    Ok(())
}

#[test]
fn a_merge_that_only_an_insurer_numbers_twice_merges_nobody() {
    let own = numbered(&[(SYSTEM, "PAT-0003")]);
    // The prior number is of the insurer alone, so nothing says whom the hospital ends.
    let insured = merge("X-7^^^INSURER~PAT-0003^^^NORTHHOSP", "X-6^^^INSURER");
    let at = |segment, field| Err(Unidentified { segment, field });
    // One name and two universal ids are two authorities.
    let named = merge("PAT-0003^^^HOSP&2.999.1&ISO", "PAT-0001^^^HOSP&2.999.2&ISO");
    assert_eq!(
        at("MRG", 1),
        events(&named, &own, (Trigger::Merge, &domains()), &key(1))
    );
    assert_eq!(
        at("MRG", 1),
        events(&insured, &own, (Trigger::Merge, &domains()), &key(1))
    );
    // The insurer and the hospital gave the same number, so its authority is not known.
    let alike = merge("PAT-0003^^^INSURER~PAT-0003^^^NORTHHOSP", "X-6^^^INSURER");
    assert_eq!(
        at("PID", 3),
        events(&alike, &own, (Trigger::Merge, &domains()), &key(1))
    );
}

/// Returns the number `merge` ends and the one that goes on, of a patient with the
/// numbers `own` in the domain of the source.
fn merged(merge: &Message, own: &[&str]) -> Result<(String, String), Unidentified> {
    let own: Vec<(&str, &str)> = own.iter().map(|number| (SYSTEM, *number)).collect();
    let stored = events(
        merge,
        &numbered(&own),
        (Trigger::Merge, &domains()),
        &key(1),
    )?;
    let statement = stored.first().expect("one event for the one MRG");
    let survivor = statement
        .patient
        .get("link")
        .and_then(Value::as_array)
        .and_then(|links| links.first())
        .and_then(|link| link.get("other")?.get("identifier")?.get("value")?.as_str())
        .expect("the number that goes on");
    Ok((statement.event.entity.clone(), String::from(survivor)))
}

const AT_PID_3: Unidentified = Unidentified {
    segment: "PID",
    field: 3,
};

const AT_MRG_1: Unidentified = Unidentified {
    segment: "MRG",
    field: 1,
};

/// The name decides the system of a universal id without a URI, so two hospitals that
/// share the id of their group are two authorities.
#[test]
fn a_merge_never_pairs_two_hospitals_that_share_a_universal_id_without_a_uri() {
    for id in [
        "group.example&DNS",
        "group.example&L",
        "group.example&M",
        "group.example&iso",
        "group.example",
        "2.999.7&iso",
        "2.999.7",
    ] {
        let two = merge(&format!("10^^^HOSPA&{id}"), &format!("9^^^HOSPB&{id}"));
        assert_eq!(Err(AT_MRG_1), merged(&two, &["10"]), "{id}");
        let one = merge(
            &format!("10^^^HOSPA&{id}"),
            &format!("9^^^HOSPB&{id}~8^^^HOSPA&{id}"),
        );
        let ended = (String::from("8"), String::from("10"));
        assert_eq!(Ok(ended), merged(&one, &["10"]), "{id}");
    }
    // The type is a part of the authority as well.
    let typed = merge("10^^^HOSPA&group.example&DNS", "9^^^HOSPA&group.example&L");
    assert_eq!(Err(AT_MRG_1), merged(&typed, &["10"]));
}

/// The hospital's number stands in PID-2 or PID-4 (HL7 v2.5.1 §3.4.2.2 and §3.4.2.4),
/// and PID-3 has the same number of an insurer, whose prior number says nothing of it.
#[test]
fn a_number_the_whole_pid_has_from_two_authorities_merges_nobody() {
    for numbers in [
        "10^^^HOSP|10^^^INSURER|",
        "|10^^^INSURER|10^^^HOSP",
        "10^^^INSURER|10^^^HOSP|",
        // The source names the hospital for a bare number of PID-3.
        "|10~10^^^INSURER|",
        "|10^^^INSURER~10|",
    ] {
        for prior in ["9^^^INSURER", "9^^^HOSP"] {
            let two = merge_of(numbers, prior);
            assert_eq!(Err(AT_PID_3), merged(&two, &["10"]), "{numbers} {prior}");
        }
    }
}

#[test]
fn a_merge_takes_the_number_of_pid_3_beside_the_older_fields() {
    let ended = || Ok((String::from("9"), String::from("10")));
    for numbers in [
        "10|10^^^HOSP|",
        "10^^^HOSP|10^^^HOSP|",
        "|10^^^HOSP|10",
        "X-7^^^INSURER|10^^^HOSP|X-8^^^REGISTER",
    ] {
        let merge = merge_of(numbers, "9^^^HOSP");
        assert_eq!(ended(), merged(&merge, &["10"]), "{numbers}");
    }
    let older = merge_of("500^^^HOSP|10^^^HOSP|", "9^^^HOSP");
    assert_eq!(ended(), merged(&older, &["500", "10"]));
}

#[test]
fn a_number_is_never_merged_into_itself() {
    let itself = merge("10^^^HOSP", "10^^^HOSP");
    let refused = merged(&itself, &["10"]);
    assert_eq!(Err(AT_MRG_1), refused);
    let said = AT_MRG_1.to_string();
    assert!(
        said.contains("MRG-1") && said.contains("nobody is merged"),
        "{said}"
    );
    assert!(said.contains("another number"), "{said}");
    // The real pair stands behind the number that is in both fields.
    let ended = || Ok((String::from("9"), String::from("10")));
    let listed = merge("9^^^HOSP~10^^^HOSP", "9^^^HOSP");
    assert_eq!(ended(), merged(&listed, &["9", "10"]));
    let repeated = merge("10^^^HOSP", "10^^^HOSP~9^^^HOSP");
    assert_eq!(ended(), merged(&repeated, &["10"]));
    let own = numbered(&[(SYSTEM, "10")]);
    assert_eq!(1, unmerged(&repeated, &own, &domains()).len());
}

#[test]
fn only_another_number_in_the_mrg_of_an_a06_or_a07_is_told() {
    let sent = |event: &str, prior: &str| {
        let header = format!(
            "MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTH|20260925090000+0200||ADT^{event}^ADT_A06|MSG-1|P|2.5.1"
        );
        let mrg = format!("MRG|{prior}");
        let told = prior_beside_a_visit(&message(&[
            header.as_str(),
            "PID|1|7|10^^^HOSP^MR",
            mrg.as_str(),
        ]));
        told.iter()
            .filter_map(|at| at.repetition)
            .collect::<Vec<_>>()
    };
    let none: Vec<usize> = Vec::new();
    for event in ["A06", "A07"] {
        for same in ["10^^^HOSP^MR", "10", "7^^^HOSP", ""] {
            assert_eq!(none, sent(event, same), "{event} {same}");
        }
        assert_eq!(vec![1], sent(event, "9^^^HOSP"), "{event}");
        assert_eq!(vec![2], sent(event, "10^^^HOSP~10^^^INSURER"), "{event}");
    }
    assert_eq!(none, sent("A02", "9^^^HOSP"));
}
