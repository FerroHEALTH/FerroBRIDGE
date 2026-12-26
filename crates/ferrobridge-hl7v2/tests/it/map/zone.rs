// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Which zone a time is read in, and when a result takes the time of its
//! analysis (HL7 v2.4 §2.9.47 and §2.16.9.7).

use ferrobridge_hl7v2::map::convert::ConvertError;
use ferrobridge_hl7v2::map::encapsulated::MediaTypes;
use ferrobridge_hl7v2::map::zone::{LocalOffset, LocalZone, Occurrence, Reading};
use ferrobridge_hl7v2::map::{Mapped, Outcome, map};
use fhir_types::codec::Value;

use crate::fixtures;
use crate::map::{resources, tables};
use crate::support;

/// A zone two hours ahead in which every time at 02 o'clock occurs twice.
#[derive(Debug)]
struct Synthetic;

impl LocalZone for Synthetic {
    fn offset(&self, digits: &str) -> Option<LocalOffset> {
        let twice = digits.get(8..10) == Some("02");
        Some(LocalOffset {
            offset: String::from("+0200"),
            occurrence: if twice {
                Occurrence::Twice
            } else {
                Occurrence::Once
            },
        })
    }
}

/// Maps a result of a message made at `made`, whose order was at `ordered`,
/// whose observation was at `observed` and whose analysis was at `analysed`.
async fn mapped(
    made: &str,
    [ordered, observed, analysed]: [&str; 3],
    zone: Option<&dyn LocalZone>,
) -> Mapped {
    let header =
        format!("MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|{made}||ORU^R01^ORU_R01|MSG00020|P|2.5.1");
    let order = format!("OBR|1|PLC-1|FIL-1|2345-7^Glucose^LN|||{ordered}");
    let result = format!(
        "OBX|1|NM|2345-7^Glucose^LN||5.4|mmol/L^mmol/L^UCUM|||||F|||{observed}|||||{analysed}"
    );
    let message = fixtures::message(&[
        header.as_bytes(),
        b"PID|1||PAT-0002^^^&2.999.1&ISO^MR||Doe^Anna",
        order.as_bytes(),
        result.as_bytes(),
    ]);
    let (_server, client) = tables().serve().await;
    let parsed = support::parsed(&message);
    map(
        Reading::from(&parsed).in_zone(zone),
        support::shipped(),
        Some(&client),
        &MediaTypes::default(),
    )
    .await
    .expect("the message maps")
}

/// Returns the `effectiveDateTime` of the one Observation of `mapped`.
fn effective(mapped: &Mapped) -> Option<String> {
    let observation = resources(mapped.bundle(), "Observation")
        .into_iter()
        .next()?;
    observation
        .get("effectiveDateTime")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

#[tokio::test]
async fn the_time_of_the_analysis_is_in_the_extension_that_names_it() {
    let times = [
        "20260925120000+0200",
        "20260925120000+0200",
        "20260925130000+0200",
    ];
    let mapped = mapped("20260925143000+0200", times, None).await;
    let observations = resources(mapped.bundle(), "Observation");
    let extensions = observations[0].get("extension").and_then(Value::as_array);
    let named: Vec<_> = extensions
        .unwrap_or_default()
        .iter()
        .map(|extension| {
            let text = |name| extension.get(name).and_then(Value::as_str);
            (text("url"), text("valueDateTime"))
        })
        .collect();
    assert_eq!(
        vec![(
            Some("http://hl7.org/fhir/StructureDefinition/observation-analysis-date-time"),
            Some("2026-09-25T13:00:00+02:00")
        )],
        named
    );
}

/// Whether `mapped` holds a time no zone was found for.
fn unzoned(mapped: &Mapped) -> bool {
    mapped.outcomes().iter().any(|outcome| {
        matches!(
            outcome,
            Outcome::Unconvertible {
                error: ConvertError::NoOffset,
                ..
            }
        )
    })
}

#[tokio::test]
async fn a_time_is_read_in_the_first_zone_that_is_named() {
    let zone: &dyn LocalZone = &Synthetic;
    for (made, observed, zone, expected) in [
        (
            "20260925143000+0100",
            "20260925130000-0500",
            Some(zone),
            Some("2026-09-25T13:00:00-05:00"),
        ),
        (
            "20260925143000+0100",
            "20260925130000",
            Some(zone),
            Some("2026-09-25T13:00:00+01:00"),
        ),
        (
            "20260925143000",
            "20260925130000",
            Some(zone),
            Some("2026-09-25T13:00:00+02:00"),
        ),
        ("20260925143000", "20260925130000", None, None),
    ] {
        let mapped = mapped(made, ["", observed, ""], zone).await;
        assert_eq!(expected, effective(&mapped).as_deref(), "{made} {observed}");
        assert_eq!(expected.is_none(), unzoned(&mapped), "{made} {observed}");
        assert_eq!(0, mapped.clock_changes().len());
    }
}

#[tokio::test]
async fn a_date_without_a_time_needs_no_zone() {
    let mapped = mapped("20260925143000+0100", ["", "20260925", ""], None).await;
    assert_eq!(Some("2026-09-25"), effective(&mapped).as_deref());
}

#[tokio::test]
async fn a_time_the_clock_was_changed_over_is_read_and_counted() {
    let mapped = mapped("20260925143000", ["", "202609250230", ""], Some(&Synthetic)).await;
    assert_eq!(
        Some("2026-09-25T02:30:00+02:00"),
        effective(&mapped).as_deref()
    );
    let [change] = mapped.clock_changes() else {
        panic!("one clock change, got {:?}", mapped.clock_changes());
    };
    assert_eq!(Occurrence::Twice, change.occurrence);
    assert_eq!(
        ("OBX", Some(14)),
        (change.at.segment.as_ref(), change.at.field)
    );
    assert_eq!(Some(&1), mapped.counts().get("clock-change"));
}

#[tokio::test]
async fn a_result_takes_the_time_of_its_analysis_when_nothing_else_dates_it() {
    let made = "20260925143000+0200";
    let (first, second) = ("20260925120000+0200", "20260925130000+0200");
    for (times, expected) in [
        (["", "", second], Some("2026-09-25T13:00:00+02:00")),
        (["", first, second], Some("2026-09-25T12:00:00+02:00")),
        ([first, "", second], None),
        (["", "", ""], None),
    ] {
        let mapped = mapped(made, times, None).await;
        assert_eq!(expected, effective(&mapped).as_deref(), "{times:?}");
    }
}
