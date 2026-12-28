// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Each order names its own doctor in every version of HL7 v2, whose message
//! structures group the ORC and the OBR of an order each in their own way.

use std::error::Error;

use ferrobridge_hl7v2::map::encapsulated::MediaTypes;
use ferrobridge_hl7v2::map::map;
use ferrobridge_hl7v2::map::maps::Maps;
use ferrobridge_hl7v2::map::terminology::Terminology;
use ferrobridge_server::hl7v2::author::{authors, by_entry};

use super::super::reports::answered_in;
use super::super::{segments, terminology_stub};
use super::{
    DANA, EVA, INES, Named, OMAR, OPERATOR, control, interpreted, names_in, parsed, recorded,
    request, result,
};

/// The versions that place the ORC of a report each in their own way: 2.3.1 has
/// no tree of its own and is read by that of 2.9.1, 2.5.1 has the ORC beside the
/// OBR, and 2.8 and 2.9.1 have it in a group of its own there.
const VERSIONS: [&str; 4] = ["2.3.1", "2.5.1", "2.8", "2.9.1"];

/// Whom the message of `kind` with `segments`, mapped by the maps the face runs,
/// names for each resource of the type `wanted`, in the order of the Bundle.
async fn by_the_maps(
    (kind, version): (&str, &str),
    segments: &[String],
    wanted: &str,
) -> Result<Vec<Option<(String, bool)>>, Box<dyn Error>> {
    let patient = "PID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam".to_owned();
    let event = segments.iter().take_while(|one| one.starts_with("EVN"));
    let (event, rest) = segments.split_at(event.count());
    let parsed = parsed(kind, version, &[event, &[patient], rest].concat())?;
    let (_server, client) = terminology_stub().await;
    let client = Terminology::new(client);
    let types = MediaTypes::default();
    let mapped = map(&parsed, Maps::corrected(), Some(&client), &types).await?;
    let origins = by_entry(mapped.bundle(), mapped.origins());
    let found = authors(&parsed, mapped.bundle(), &origins);
    let entries = mapped.bundle().get("entry").and_then(|all| all.as_array());
    let is_wanted = |entry: &&fhir_types::codec::Value| {
        let resource = entry.get("resource");
        let kind = resource.and_then(|resource| resource.get("resourceType"));
        kind.and_then(|kind| kind.as_str()) == Some(wanted)
    };
    Ok(entries
        .unwrap_or_default()
        .iter()
        .filter(is_wanted)
        .map(|entry| {
            let named = found.by_entry.get(entry.get("fullUrl")?.as_str()?)?;
            Some((named.name.clone(), named.stated))
        })
        .collect())
}

/// `expected` as [`by_the_maps`] gives it.
fn owned(expected: &[Named]) -> Vec<Option<(String, bool)>> {
    expected
        .iter()
        .map(|named| named.map(|(name, stated)| (name.to_owned(), stated)))
        .collect()
}

#[tokio::test]
async fn a_report_names_the_doctor_of_its_own_group_in_every_version() -> Result<(), Box<dyn Error>>
{
    let potassium = |observer| result("1111-1", "30000", observer);
    let sodium = |observer| result("2222-2", "30000", observer);
    let (dana, eva, omar) = (
        Some(("Dana Doctor", false)),
        Some(("Eva Observer", false)),
        Some(("Omar Observer", true)),
    );
    let cases: [(&str, Vec<String>, Vec<Named>); 6] = [
        (
            "OBR-16 alone",
            vec![control(""), request("FILLED-1", DANA), potassium("")],
            vec![dana],
        ),
        (
            "ORC-12 alone",
            vec![control(DANA), request("FILLED-1", ""), potassium("")],
            vec![dana],
        ),
        (
            "OBX-16 before both",
            vec![control(DANA), request("FILLED-1", EVA), potassium(OMAR)],
            vec![omar],
        ),
        (
            "OBR-16 of each of two",
            vec![
                control(""),
                request("FILLED-1", DANA),
                potassium(""),
                control(""),
                request("FILLED-2", EVA),
                sodium(""),
            ],
            vec![dana, eva],
        ),
        (
            "ORC-12 of each of two",
            vec![
                control(DANA),
                request("FILLED-1", ""),
                potassium(""),
                control(EVA),
                request("FILLED-2", ""),
                sodium(""),
            ],
            vec![dana, eva],
        ),
        (
            "one that names nobody and one that names its observer",
            vec![
                control(""),
                request("FILLED-1", ""),
                potassium(""),
                control(EVA),
                request("FILLED-2", ""),
                sodium(OMAR),
            ],
            vec![None, omar],
        ),
    ];
    for version in VERSIONS {
        for (case, segments, expected) in &cases {
            let kind = ("ORU^R01^ORU_R01", version);
            let named = by_the_maps(kind, segments, "DiagnosticReport").await?;
            assert_eq!(owned(expected), named, "{version}: {case}");
            let named = by_the_maps(kind, segments, "Observation").await?;
            assert_eq!(owned(expected), named, "{version}, each result: {case}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn who_interpreted_a_report_is_read_in_every_version() -> Result<(), Box<dyn Error>> {
    let segments = [
        control(DANA),
        interpreted("FILLED-1", DANA, INES),
        result("1111-1", "30000", OMAR),
    ];
    for version in VERSIONS {
        let kind = ("ORU^R01^ORU_R01", version);
        let named = by_the_maps(kind, &segments, "DiagnosticReport").await?;
        assert_eq!(
            owned(&[Some(("Ines Interpreter", true))]),
            named,
            "{version}"
        );
    }
    Ok(())
}

// The ORC of a report by specimen stands after its OBR, from 2.8 in a group of its own.
#[tokio::test]
async fn a_report_by_specimen_names_the_doctor_of_its_own_orc() -> Result<(), Box<dyn Error>> {
    let specimen = |number: &str| format!("SPM|1|{number}||BLD^Whole blood^HL70487");
    let segments = [
        specimen("SPC-1"),
        request("FILLED-1", ""),
        control(DANA),
        result("1111-1", "30000", ""),
        specimen("SPC-2"),
        request("FILLED-2", ""),
        control(EVA),
        result("2222-2", "30000", ""),
    ];
    let expected = owned(&[Some(("Dana Doctor", false)), Some(("Eva Observer", false))]);
    for version in ["2.5.1", "2.8", "2.9.1"] {
        let kind = ("OUL^R22^OUL_R22", version);
        let named = by_the_maps(kind, &segments, "DiagnosticReport").await?;
        assert_eq!(expected, named, "{version}");
    }
    Ok(())
}

// The guide makes no ServiceRequest of an order that has no subject beside it, so the
// observation made for the order tells here whose it is.
#[tokio::test]
async fn an_observation_of_an_order_names_who_ordered_it_in_every_tree()
-> Result<(), Box<dyn Error>> {
    let segments = [
        control(""),
        request("", DANA),
        result("1111-1", "30000", ""),
        control(EVA),
        request("", ""),
    ];
    let expected = owned(&[Some(("Dana Doctor", true))]);
    for (kind, version) in [
        ("ORM^O01^ORM_O01", "2.3"),
        ("ORM^O01^ORM_O01", "2.5.1"),
        ("OML^O21^OML_O21", "2.5.1"),
        ("OML^O21^OML_O21", "2.8"),
        ("OML^O21^OML_O21", "2.9.1"),
    ] {
        let named = by_the_maps((kind, version), &segments, "Observation").await?;
        assert_eq!(expected, named, "{kind} {version}");
    }
    Ok(())
}

#[test]
fn each_of_two_orders_names_who_ordered_it_in_every_tree() -> Result<(), Box<dyn Error>> {
    let order = [
        control(DANA),
        request("", ""),
        control(""),
        request("", EVA),
    ];
    let given = "RXA|0|1|20260925120000+0200||998^Synthetic vaccine^CVX|999";
    let vaccination = [
        control(DANA),
        given.to_owned(),
        control(EVA),
        given.to_owned(),
    ];
    let of = |kind: &str, versions: &[&str], segments: &[String], (own, stated)| {
        // The tree of ORM_O01 at 2.4 has the orders below the insurance of the visit.
        let patient = ["PID|1||PAT-1||Synthetic^Sam", "PV1|1|O", "IN1|1|PLAN-1"].map(String::from);
        let segments = [patient.as_slice(), segments].concat();
        for version in versions {
            names_in(
                kind,
                version,
                &segments,
                &[
                    (
                        ("first", Some(("ORC", 1)), &[]),
                        Some(("Dana Doctor", stated)),
                    ),
                    (
                        ("its own", Some((own, 1)), &[]),
                        Some(("Dana Doctor", stated)),
                    ),
                    (
                        ("second", Some(("ORC", 2)), &[]),
                        Some(("Eva Observer", stated)),
                    ),
                    (
                        ("of it", Some((own, 2)), &[]),
                        Some(("Eva Observer", stated)),
                    ),
                ],
            )?;
        }
        Ok::<(), Box<dyn Error>>(())
    };
    let ordered = ["2.3", "2.3.1", "2.4", "2.5", "2.5.1", "2.8"];
    of("ORM^O01^ORM_O01", &ordered, &order, ("OBR", true))?;
    let every = ["2.3.1", "2.4", "2.5.1", "2.8", "2.9.1"];
    of("OML^O21^OML_O21", &every, &order, ("OBR", true))?;
    of("OMG^O19^OMG_O19", &every, &order, ("OBR", true))?;
    of("VXU^V04^VXU_V04", &every, &vaccination, ("RXA", false))
}

#[tokio::test]
async fn a_message_of_every_version_stores_each_time_under_its_own_doctor()
-> Result<(), Box<dyn Error>> {
    for version in VERSIONS {
        let (ack, reports) = answered_in(
            version,
            &[
                control(DANA),
                request("FILLED-1", ""),
                result("1111-1", "20000", OMAR),
                result("1111-1", "30000", ""),
                control(""),
                request("FILLED-2", EVA),
                result("2222-2", "30000", ""),
            ],
        )
        .await?;
        let mut named = recorded(&reports);
        named.sort_unstable();
        assert_eq!(
            vec![
                (Some("FILLED-1"), Some("Dana Doctor"), false),
                (Some("FILLED-1"), Some("Omar Observer"), true),
                (Some("FILLED-2"), Some("Eva Observer"), false),
            ],
            named,
            "{version}"
        );
        assert!(segments(&ack, "ERR").is_empty(), "{version}: {ack}");
    }
    Ok(())
}

/// HL7 v2.5.1 §4.17.6: each vaccination stands in a group with its ORC, its RXA and what was
/// observed beside it.
#[tokio::test]
async fn a_vaccination_names_who_gave_it_in_every_version() -> Result<(), Box<dyn Error>> {
    let given = |who: &str, notes: &str| {
        format!(
            "RXA|0|1|20260925120000+0200||141^Influenza^CVX|0.5|mL^mL^UCUM||{notes}|{who}||||||||||CP"
        )
    };
    let beside = "OBX|1|CE|A-1^Paid by^L||P^Self^L||||||F|||||".to_owned() + EVA;
    let seen = "00^New record^NIP001";
    for version in VERSIONS {
        let named = by_the_maps(
            ("VXU^V04^VXU_V04", version),
            &[
                control(DANA),
                given(OMAR, seen),
                beside.clone(),
                control(DANA),
                given("", seen),
                beside.clone(),
                control(""),
                given("", seen),
                control(DANA),
                given(OMAR, "01^Historical information^NIP001"),
            ],
            "Immunization",
        )
        .await?;
        assert_eq!(
            owned(&[
                Some(("Omar Observer", true)),
                Some(("Dana Doctor", false)),
                None,
                Some(("Omar Observer", false)),
            ]),
            named,
            "{version}"
        );
    }
    Ok(())
}

/// HL7 v2.5.1 §9.5.2: a letter stands in no group, and the orders it is about stand before it.
#[tokio::test]
async fn a_letter_names_who_wrote_it_in_every_version() -> Result<(), Box<dyn Error>> {
    let order = |provider: &str| [control(provider), request("FILLED-1", "")];
    for version in VERSIONS {
        for (writer, orders, expected) in [
            (OMAR, order(DANA).to_vec(), ("Omar Observer", true)),
            ("", order(DANA).to_vec(), ("Dana Doctor", false)),
            (
                "",
                [order(DANA), order(EVA)].concat(),
                ("Olive Operator", false),
            ),
        ] {
            let mut segments = vec![OPERATOR.to_owned(), String::from("PV1|1|O")];
            segments.extend(orders);
            segments.push(format!(
                "TXA|1|11488-4^Note^LN|TX|20260925120000+0200|||||{writer}|||DOC-1|||||AU"
            ));
            segments.push(String::from("OBX|1|TX|1^Findings^L||Seen today.||||||F"));
            let kind = ("MDM^T02^MDM_T02", version);
            let named = by_the_maps(kind, &segments, "DocumentReference").await?;
            assert_eq!(owned(&[Some(expected)]), named, "{version}: {segments:?}");
        }
    }
    Ok(())
}
