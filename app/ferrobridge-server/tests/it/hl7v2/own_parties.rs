// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Each report of a message names the laboratory (OBX-23), the ordering facility
//! (ORC-21) and the device (OBX-18) of its own group, and a group that names none
//! takes none of another (#3378). Every name here is invented.

use std::error::Error;

use serde_json::json;

use super::authors::{DANA, request, result};
use super::reports::{answered, compositions, filler, message, started, started_as};
use super::{CONTROL_ID, Lane, NORTHLAB_SUBJECT, face_settings, route, segments};

/// The versions that place the ORC and the OBR of a report each in their own way.
const VERSIONS: [&str; 4] = ["2.3.1", "2.5.1", "2.8", "2.9.1"];

/// An ORC whose ordering facility (ORC-21) is `facility`.
fn ordered_at(facility: &str) -> String {
    format!("ORC|RE{}{facility}", "|".repeat(20))
}

/// An OBX of the test `code` at the `minute` of one o'clock, measured by `device`
/// (OBX-18) and performed by `laboratory` (OBX-23).
fn measured((code, minute): (&str, &str), device: &str, laboratory: &str) -> String {
    format!("{}||{device}|||||{laboratory}", result(code, minute, ""))
}

/// The face's settings, with the two ordering facilities among its routes.
fn listing() -> Result<Lane, Box<dyn Error>> {
    let mut lane = face_settings(true);
    let routes = lane.source()["routes"].as_array_mut().ok_or("the routes")?;
    for facility in ["DESK-A", "DESK-B"] {
        routes.push(route("LAB", facility, Some(NORTHLAB_SUBJECT), &[]));
    }
    Ok(lane)
}

/// The reports the CDR receives of an ORU^R01 of `orders` in the HL7 `version` from
/// the sender of `lane`, each by its filler number and what stands at each of
/// `paths`, sorted.
async fn named(
    (lane, version): (Lane, &str),
    orders: &[String],
    paths: [&str; 2],
) -> Result<Vec<(String, [Option<String>; 2])>, Box<dyn Error>> {
    let (running, _) = started_as(lane).await?;
    let ack = running.send(&message(version, orders)).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{version}: {ack}"
    );
    let reports = compositions(&running).await?;
    running.stop().await?;
    let mut found = reports
        .iter()
        .map(|report| {
            let at = |path: &str| Some(report.pointer(path)?.as_str()?.to_owned());
            let number = filler(report).ok_or("a filler number")?;
            Ok((number.to_owned(), paths.map(at)))
        })
        .collect::<Result<Vec<_>, Box<dyn Error>>>()?;
    found.sort();
    Ok(found)
}

/// A report `number` with what [`named`] finds at its two paths.
fn report(number: &str, found: [Option<&str>; 2]) -> (String, [Option<String>; 2]) {
    (number.to_owned(), found.map(|one| one.map(str::to_owned)))
}

#[tokio::test]
async fn each_report_names_its_own_laboratory_and_ordering_facility() -> Result<(), Box<dyn Error>>
{
    let (first, second) = ("Laboratory A^^^^^^^^^LAB-A", "Laboratory B^^^^^^^^^LAB-B");
    let orders = [
        ordered_at("Desk A^^^^^^^^^DESK-A"),
        request("FILLED-1", DANA),
        measured(("1111-1", "30000"), "", first),
        ordered_at("Desk B^^^^^^^^^DESK-B"),
        request("FILLED-2", DANA),
        measured(("2222-2", "30000"), "", second),
        ordered_at(""),
        request("FILLED-3", DANA),
        measured(("3333-3", "30000"), "", ""),
        ordered_at("Desk A^^^^^^^^^DESK-A"),
        request("FILLED-4", DANA),
        measured(("4444-4", "20000"), "", ""),
        measured(("4444-4", "30000"), "", second),
    ];
    let paths = [
        "/context/health_care_facility/name",
        "/feeder_audit/originating_system_audit/provider/name",
    ];
    for version in VERSIONS {
        assert_eq!(
            vec![
                report("FILLED-1", [Some("Desk A"), Some("Laboratory A")]),
                report("FILLED-2", [Some("Desk B"), Some("Laboratory B")]),
                report("FILLED-3", [Some("NORTHLAB"), None]),
                report("FILLED-4", [Some("Desk A"), None]),
                report("FILLED-4", [Some("Desk A"), Some("Laboratory B")]),
            ],
            named((listing()?, version), &orders, paths).await?,
            "{version}: none is borrowed, and each time of an order has its own laboratory"
        );
    }
    Ok(())
}

#[tokio::test]
async fn each_report_of_a_device_sender_names_its_own_device() -> Result<(), Box<dyn Error>> {
    let orders = [
        request("FILLED-1", ""),
        measured(("1111-1", "30000"), "ANALYSER-1", ""),
        request("FILLED-2", ""),
        measured(("2222-2", "30000"), "ANALYSER-2", ""),
        request("FILLED-3", ""),
        measured(("3333-3", "30000"), "", ""),
    ];
    let paths = [
        "/composer/external_ref/id/value",
        "/feeder_audit/originating_system_audit/system_id",
    ];
    for version in VERSIONS {
        let mut lane = face_settings(true);
        lane.source()["origin"] = json!("device");
        lane.source()["device_identifier_issuer"] = json!("urn:example:devices");
        assert_eq!(
            vec![
                report("FILLED-1", [Some("ANALYSER-1"); 2]),
                report("FILLED-2", [Some("ANALYSER-2"); 2]),
                report("FILLED-3", [Some("LAB"); 2]),
            ],
            named((lane, version), &orders, paths).await?,
            "{version}: one that names no device is of the sending application"
        );
    }
    Ok(())
}

/// The report stands under its device, and who validated a result stands with that result. The
/// record holds one, so each further one is told.
#[tokio::test]
async fn a_further_observer_of_a_result_of_a_device_is_told() -> Result<(), Box<dyn Error>> {
    for (observer, expected) in [
        ("OBS-1^Synthetic^Kim~OBS-2^Synthetic^Kit", true),
        ("OBS-1^Synthetic^Kim", false),
        ("", false),
    ] {
        let mut lane = face_settings(true);
        lane.source()["origin"] = json!("device");
        lane.source()["device_identifier_issuer"] = json!("urn:example:devices");
        let (running, _) = started_as(lane).await?;
        let orders = [
            request("FILLED-1", ""),
            format!("{}||ANALYSER-1", result("1111-1", "30000", observer)),
        ];
        let ack = running.send(&message("2.5.1", &orders)).await?;
        assert_eq!(
            vec![format!("MSA|AA|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{ack}"
        );
        let mut errors = segments(&ack, "ERR").into_iter();
        let is_told = errors.any(|one| one.starts_with("ERR||OBX^1^16^2|"));
        assert_eq!(expected, is_told, "{ack}");
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn an_ordering_facility_of_a_later_order_is_held_to_the_routes_too()
-> Result<(), Box<dyn Error>> {
    let (running, _) = started().await?;
    let orders = [
        ordered_at(""),
        request("FILLED-1", DANA),
        measured(("1111-1", "30000"), "", ""),
        ordered_at("Another desk^^^^^^^^^ELSEWHERE"),
        request("FILLED-2", DANA),
        measured(("2222-2", "30000"), "", ""),
    ];
    let ack = running.send(&message("2.5.1", &orders)).await?;
    assert_eq!(
        vec![format!("MSA|AE|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(
        matches!(segments(&ack, "ERR").as_slice(), [one] if one.starts_with("ERR||ORC^2^21|207")),
        "the field that names it: {ack}"
    );
    assert_eq!(0, running.contributions().await, "nothing is stored");
    running.stop().await
}

/// A report stands under one laboratory, the first its results name.
#[tokio::test]
async fn another_laboratory_of_one_report_is_told_once_with_its_places()
-> Result<(), Box<dyn Error>> {
    let first = "Laboratory A^^^^^^^^^LAB-A";
    let (second, third) = ("Laboratory B^^^^^^^^^LAB-B", "Laboratory C");
    let at = |laboratory| measured(("1111-1", "30000"), "", laboratory);
    let orders = [
        request("FILLED-1", DANA),
        at(first),
        at(second),
        at(""),
        at(third),
        at("The name of A today^^^^^^^^^LAB-A"),
        at(second),
        request("FILLED-2", DANA),
        measured(("2222-2", "30000"), "", second),
    ];
    let orders: Vec<String> = (1_usize..)
        .zip(orders)
        .map(|(place, segment)| segment.replace("^LN||5.4", &format!("^LN|{place}|5.4")))
        .collect();
    let (ack, reports) = answered(&orders).await?;
    let told: Vec<&str> = segments(&ack, "ERR")
        .into_iter()
        .filter(|error| error.contains("OBX-23"))
        .collect();
    assert!(
        matches!(
            told.as_slice(),
            [one, other] if one.starts_with("ERR||OBX^2^23~OBX^6^23|207^")
                && other.starts_with("ERR||OBX^4^23|207^")
        ),
        "one for each other laboratory, with its places: {ack}"
    );
    assert!(told.iter().all(|error| error.contains("|W|")), "{ack}");
    assert!(!ack.contains("Laboratory"), "no name: {ack}");
    let mut providers = Vec::new();
    for report in &reports {
        let provider = report.pointer("/feeder_audit/originating_system_audit/provider/name");
        providers.push((filler(report), provider.and_then(|name| name.as_str())));
    }
    providers.sort_unstable();
    assert_eq!(
        vec![
            (Some("FILLED-1"), Some("Laboratory A")),
            (Some("FILLED-2"), Some("Laboratory B")),
        ],
        providers
    );
    Ok(())
}
