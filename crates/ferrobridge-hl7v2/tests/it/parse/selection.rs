// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Structure selection from MSH-9 and the message definitions.

use ferrobridge_hl7v2::parse::Unplaced;
use ferrobridge_hl7v2::parse::structure::StructureError;

use super::{select, select_declared, with_type, with_type_at};
use crate::{fixtures, support};

#[test]
fn the_message_definition_of_the_trigger_event_selects_the_variant() {
    // HL7/v2ig input/sourceOfTruth/message/messages/ORU-R01.json names ORU_R01-A; a 2.5.1
    // sender is parsed against the one ORU_R01 of its own tables.
    assert_eq!(select(&fixtures::oru_r01()), Ok("ORU_R01"));
    assert_eq!(
        select(&with_type_at("ORU^R01^ORU_R01", "2.9.1")),
        Ok("ORU_R01-A")
    );
}

#[test]
fn a_variant_other_than_the_first_is_chosen_from_the_message_table() {
    // HL7/v2ig input/sourceOfTruth/message/messages/ADT-A04.json names ADT_A01-B.
    assert_eq!(select(&with_type("ADT^A04^ADT_A01")), Ok("ADT_A01"));
    assert_eq!(
        select(&with_type_at("ADT^A04^ADT_A01", "2.9.1")),
        Ok("ADT_A01-B")
    );
}

#[test]
fn a_structure_in_variants_no_message_definition_names_is_refused() {
    assert!(matches!(
        select(&with_type("ORU^Z99^ORU_R01")),
        Err(StructureError::Variant { ref candidates, .. })
            if candidates == &["ORU_R01-A", "ORU_R01-B", "ORU_R01-C", "ORU_R01-D"]
    ));
}

// NOTE: HL7 v2.5.1 chapter 2 §2.15.9.9; HL7/v2ig input/sourceOfTruth/message/messages/
// ADT-A08.json names ADT_A01-C, which answers for the ADT_A08 no definition carries.
#[test]
fn an_unknown_structure_falls_back_to_the_message_definition_and_is_counted() {
    // The 2.5.1 sender takes the ADT_A01 of its own tables.
    let bytes = with_type("ADT^A08^ADT_A08");
    assert_eq!(select(&bytes), Ok("ADT_A01"));
    let parsed = support::parsed(&bytes);
    assert!(
        parsed.unplaced().contains(&Unplaced::OtherStructure {
            declared: String::from("ADT_A08"),
            structure: "ADT_A01",
        }),
        "{:?}",
        parsed.unplaced()
    );
    assert!(parsed.refusals().is_empty(), "{:?}", parsed.refusals());
    let current = with_type_at("ADT^A08^ADT_A08", "2.9.1");
    assert_eq!(select(&current), Ok("ADT_A01-C"));
    let parsed = support::parsed(&current);
    assert!(
        parsed.unplaced().contains(&Unplaced::OtherStructure {
            declared: String::from("ADT_A08"),
            structure: "ADT_A01-C",
        }),
        "{:?}",
        parsed.unplaced()
    );
}

#[test]
fn a_structure_named_as_declared_counts_no_other_structure() {
    let parsed = support::parsed(&with_type("ADT^A04^ADT_A01"));
    assert!(
        parsed
            .unplaced()
            .iter()
            .all(|outcome| !matches!(outcome, Unplaced::OtherStructure { .. })),
        "{:?}",
        parsed.unplaced()
    );
}

#[test]
fn an_unknown_structure_with_no_message_definition_is_refused() {
    // ORM_O01 has no v2.9.1 message definition but the legacy tables carry it
    // (#303), so the refusal needs a structure neither source carries.
    assert!(matches!(
        select(&with_type("ORM^O01^ORM_Z01")),
        Err(StructureError::Unknown { ref name }) if name == "ORM_Z01"
    ));
    assert_eq!(select(&with_type("ORM^O01^ORM_O01")), Ok("ORM_O01"));
}

#[test]
fn a_known_structure_contradicting_the_message_definition_is_refused() {
    // ADT^A08 names ADT_A01-C, which is no variant of the ADT_A05 MSH-9.3 names.
    assert!(matches!(
        select(&with_type("ADT^A08^ADT_A05")),
        Err(StructureError::Variant { .. })
    ));
}

#[test]
fn a_message_definition_naming_a_variant_of_another_structure_is_refused() {
    // ADT^A04 names ADT_A01-B, which is no variant of the ADT_A05 MSH-9.3 names.
    assert!(matches!(
        select(&with_type("ADT^A04^ADT_A05")),
        Err(StructureError::Variant { .. })
    ));
}

// NOTE: HL7 v2.4 §3.3.12 names ADT_A09 for an A12, and v2.5.1 §3.3.12 names ADT_A12.
#[test]
fn a_cancelled_transfer_is_read_under_the_name_any_version_gives_it() {
    for (message_type, version, structure) in [
        ("ADT^A12^ADT_A09", "2.4", "ADT_A09"),
        ("ADT^A12^ADT_A12", "2.5", "ADT_A12"),
        ("ADT^A12^ADT_A12", "2.5.1", "ADT_A12"),
        ("ADT^A12^ADT_A12", "2.8.2", "ADT_A12"),
        ("ADT^A12^ADT_A12", "2.9.1", "ADT_A12"),
        ("ADT^A12", "2.3.1", "ADT_A12"),
        ("ADT^A12^ADT_A12", "2.4", "ADT_A12"),
        ("ADT^A12^ADT_A09", "2.5.1", "ADT_A09"),
        ("ADT^A12^ADT_A09", "2.9.1", "ADT_A12"),
    ] {
        assert_eq!(
            select(&with_type_at(message_type, version)),
            Ok(structure),
            "{message_type} at {version}"
        );
    }
}

#[test]
fn each_event_is_read_under_the_structure_its_own_version_names() {
    let tables = hl7v2_types::message::LEGACY.iter();
    let entries = tables.chain(hl7v2_types::message::LEGACY_EVENTS.iter());
    let entries = entries.filter(|entry| {
        ["ADT", "MDM", "ORU", "VXU"].contains(&entry.code) && !entry.event.is_empty()
    });
    let mut read = 0_usize;
    for entry in entries {
        let name = entry.structure.id;
        let message_type = format!("{}^{}^{name}", entry.code, entry.event);
        let found = select(&with_type_at(&message_type, entry.version));
        assert!(
            found.is_ok(),
            "{message_type} at {}: {found:?}",
            entry.version
        );
        read = read.saturating_add(1);
    }
    assert!(read > 0, "the tables name the structures");
}

#[test]
fn a_structure_no_version_gives_the_event_stays_refused() {
    for message_type in ["ADT^A12^ADT_A01", "ADT^A12^ADT_A05", "ADT^A02^ADT_A09"] {
        assert!(
            matches!(
                select(&with_type(message_type)),
                Err(StructureError::Variant { .. })
            ),
            "{message_type}"
        );
    }
}

// NOTE: IHE ITI TF-2 §3.8.4.1.2.1 sends every ITI-8 add or revise with MSH-9.3 `ADT_A01`.
#[test]
fn a_declared_structure_selects_the_variant_its_code_and_event_name() {
    assert!(matches!(
        select(&with_type_at("ADT^A05^ADT_A01", "2.9.1")),
        Err(StructureError::Variant { .. })
    ));
    for event in ["A01", "A04", "A05", "A08"] {
        let message_type = format!("ADT^{event}^ADT_A01");
        assert_eq!(
            select_declared(&with_type_at(&message_type, "2.5")),
            Ok("ADT_A01"),
            "{message_type} at 2.5"
        );
    }
    assert_eq!(
        select_declared(&with_type_at("ADT^A05^ADT_A01", "2.9.1")),
        select_declared(&with_type_at("ADT^A01^ADT_A01", "2.9.1")),
        "A05 takes the variant ADT^A01 names"
    );
    assert_eq!(
        select_declared(&with_type_at("ADT^A04^ADT_A01", "2.9.1")),
        Ok("ADT_A01-B"),
        "a variant the definition names is kept"
    );
}

#[test]
fn a_declared_structure_is_trusted_over_the_event_and_an_unknown_one_still_refused() {
    assert_eq!(
        select_declared(&with_type_at("ORU^Z99^ORU_R01", "2.9.1")),
        Ok("ORU_R01-A"),
        "MSH-9.3 spells ORU^R01, whose definition names ORU_R01-A"
    );
    assert!(matches!(
        select_declared(&with_type("ORM^O01^ORM_Z01")),
        Err(StructureError::Unknown { .. })
    ));
}
