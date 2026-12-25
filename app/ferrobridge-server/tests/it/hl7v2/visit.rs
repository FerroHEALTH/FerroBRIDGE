// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What each ADT message states about its visit, and what it does to the
//! visit as the earlier messages left it, in every order of arrival
//! (HL7 v2.4 chapter 3).

use ferrobridge_hl7v2::decode::{self, Charset};
use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::Message;
use ferrobridge_server::hl7v2::visit::plan::{Plan, Refusal, decide, time_items};
use ferrobridge_server::hl7v2::visit::read::{
    Edit, NoVisit, Said, Trigger, Unreadable, number, said, trigger,
};
use ferrobridge_server::identity::placed::Issuer;
use ferrobridge_server::identity::visit::{Holds, Standing, TimeSource, VisitField, VisitRecord};
use std::error::Error;

/// The sender of every message of this module.
const SENDER: (&str, &str) = ("ADMIT", "NORTHHOSP");

/// The fields of one ADT message a case sets.
#[derive(Debug, Clone, Copy, Default)]
struct Adt<'a> {
    /// EVN-2, when the event was recorded.
    recorded: &'a str,
    /// EVN-6, when it occurred.
    occurred: &'a str,
    /// PV1-2, the patient class.
    class: &'a str,
    /// PV1-3, the place.
    place: &'a str,
    /// PV1-19, the visit number.
    number: &'a str,
    /// PV1-44, the admit time.
    admitted: &'a str,
    /// PV1-45, the discharge time.
    discharged: &'a str,
}

impl Adt<'_> {
    /// Returns the message of trigger `event`.
    fn message(self, event: &str) -> Result<Message, Box<dyn Error>> {
        let mut visit = vec![""; 46];
        for (position, value) in [
            (0, "PV1"),
            (1, "1"),
            (2, self.class),
            (3, self.place),
            (19, self.number),
            (44, self.admitted),
            (45, self.discharged),
        ] {
            *visit.get_mut(position).ok_or("a PV1 field")? = value;
        }
        let text = [
            format!(
                "MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTH|20260301235900+0000||ADT^{event}|MSG-1|P|2.4"
            ),
            format!("EVN|{event}|{}||||{}", self.recorded, self.occurred),
            String::from("PID|1||PAT-0002^^^NORTHHOSP^MR||Doe^Anna"),
            visit.join("|"),
        ]
        .join("\r");
        let decoded = decode::decode(text.as_bytes(), Charset::Ascii)?;
        Ok(ferrobridge_hl7v2::parse::lex::lex(&decoded.text, decoded.charset)?.message)
    }

    /// Returns what the message of trigger `event` states.
    fn said(self, event: &str) -> Result<Said, Box<dyn Error>> {
        let message = self.message(event)?;
        let trigger = trigger(&message).ok_or("a visit trigger")?;
        Ok(said(&message, trigger, &Zones::of(&message, None))?)
    }
}

/// Returns a message recorded at `hour` on one day, its place `ward`.
fn at<'a>(recorded: &'a str, ward: &'a str) -> Adt<'a> {
    Adt {
        recorded,
        place: ward,
        class: "I",
        number: "V-1",
        ..Adt::default()
    }
}

/// The hours the cases record their events at.
const NINE: &str = "20260301090000+0000";
const TEN: &str = "20260301100000+0000";
const ELEVEN: &str = "20260301110000+0000";
const NOON: &str = "20260301120000+0000";

/// Runs `messages` in order from a visit nobody knows, and returns the record
/// that stands with the plan of the last one.
fn run(messages: &[Said]) -> Result<(Option<VisitRecord>, Plan), Box<dyn Error>> {
    let mut record = None;
    let mut last = Plan::Superseded;
    for said in messages {
        last = decide(record.as_ref(), said)?;
        match &last {
            Plan::Open { next, .. }
            | Plan::Change { next, .. }
            | Plan::Withdraw { next }
            | Plan::Remember { next } => record = Some(next.clone()),
            Plan::Superseded => {}
        }
    }
    Ok((record, last))
}

/// Returns what `record` holds for `field`.
fn holds(record: Option<&VisitRecord>, field: VisitField) -> Option<Holds> {
    record?.marks.get(&field).map(|mark| mark.holds)
}

/// Returns the time `plan` gives `field`, with its source.
fn time_of(plan: &Plan, field: VisitField) -> Option<(String, TimeSource)> {
    let (Plan::Open { edits, .. } | Plan::Change { edits, .. }) = plan else {
        return None;
    };
    match edits.get(&field)? {
        Edit::Time { text, source } => Some((text.clone(), *source)),
        Edit::Take | Edit::Clear => None,
    }
}

#[test]
fn each_visit_trigger_is_read_and_no_other_message() -> Result<(), Box<dyn Error>> {
    for (event, expected) in [
        ("A01", Some(Trigger::Open)),
        ("A02", Some(Trigger::Transfer)),
        ("A03", Some(Trigger::Discharge)),
        ("A04", Some(Trigger::Open)),
        ("A05", None),
        ("A08", Some(Trigger::Update)),
        ("A11", Some(Trigger::CancelOpen)),
        ("A12", Some(Trigger::CancelTransfer)),
        ("A13", Some(Trigger::CancelDischarge)),
        ("A28", None),
        ("A40", None),
    ] {
        assert_eq!(
            expected,
            trigger(&at(NINE, "W1").message(event)?),
            "{event}"
        );
    }
    Ok(())
}

#[test]
fn a_visit_number_is_read_with_the_authority_that_assigned_it() -> Result<(), Box<dyn Error>> {
    for (field, expected) in [
        (
            "V-1",
            Issuer::Sender {
                application: "ADMIT",
                facility: "NORTHHOSP",
            },
        ),
        (
            "V-1^^^VISITS",
            Issuer::Namespace {
                id: "VISITS",
                facility: "NORTHHOSP",
            },
        ),
        (
            "V-1^^^VISITS&2.999.1&ISO^VN",
            Issuer::Universal {
                id: "2.999.1",
                kind: "ISO",
            },
        ),
    ] {
        let message = Adt {
            number: field,
            ..at(NINE, "W1")
        }
        .message("A01")?;
        assert_eq!(Ok((expected, "V-1")), number(&message, SENDER), "{field}");
    }
    Ok(())
}

#[test]
fn a_message_without_a_visit_to_store_says_which_way() -> Result<(), Box<dyn Error>> {
    for (class, visit, expected) in [
        ("I", "", NoVisit::Unnumbered),
        ("P", "V-1", NoVisit::Planned),
        ("N", "V-1", NoVisit::Absent),
    ] {
        let message = Adt {
            class,
            number: visit,
            ..at(NINE, "W1")
        }
        .message("A08")?;
        assert_eq!(Err(expected), number(&message, SENDER), "{class}");
    }
    Ok(())
}

#[test]
fn an_admission_takes_its_time_from_the_best_field_that_names_one() -> Result<(), Box<dyn Error>> {
    for (admitted, occurred, expected) in [
        (NINE, TEN, ("2026-03-01T09:00:00+00:00", TimeSource::Stated)),
        ("", TEN, ("2026-03-01T10:00:00+00:00", TimeSource::Occurred)),
        ("", "", ("2026-03-01T11:00:00+00:00", TimeSource::Recorded)),
    ] {
        let said = Adt {
            occurred,
            admitted,
            ..at(ELEVEN, "W1")
        }
        .said("A01")?;
        let plan = decide(None, &said)?;
        assert_eq!(
            Some((expected.0.to_owned(), expected.1)),
            time_of(&plan, VisitField::Start)
        );
    }
    Ok(())
}

#[test]
fn a_time_that_is_none_refuses_the_message_and_is_never_replaced() -> Result<(), Box<dyn Error>> {
    let message = Adt {
        admitted: "yesterday",
        ..at(NINE, "W1")
    }
    .message("A01")?;
    assert_eq!(
        Err(Unreadable::Time {
            segment: "PV1",
            field: 44
        }),
        said(&message, Trigger::Open, &Zones::of(&message, None))
    );
    Ok(())
}

#[test]
fn a_time_nobody_stated_is_named_in_the_record_until_one_is_stated() -> Result<(), Box<dyn Error>> {
    let recorded = at(ELEVEN, "W1").said("A01")?;
    let (record, _) = run(std::slice::from_ref(&recorded))?;
    let record = record.ok_or("the visit is known")?;
    let items = time_items(&record, Some("ADMIT"));
    let named: Vec<(&str, &str)> = items
        .iter()
        .map(|item| (item.kind.as_str(), item.id.as_str()))
        .collect();
    assert_eq!(vec![("visit-start-read-from", "EVN-2")], named);

    let stated = Adt {
        admitted: NINE,
        ..at(NOON, "")
    }
    .said("A08")?;
    let (record, plan) = run(&[recorded, stated])?;
    assert_eq!(
        Some((
            String::from("2026-03-01T09:00:00+00:00"),
            TimeSource::Stated
        )),
        time_of(&plan, VisitField::Start),
        "the stated time corrects the recorded one"
    );
    let record = record.ok_or("the visit is known")?;
    assert_eq!(0, time_items(&record, Some("ADMIT")).len());
    Ok(())
}

#[test]
fn a_stated_admission_stands_whatever_order_the_messages_arrive_in() -> Result<(), Box<dyn Error>> {
    let recorded = at(ELEVEN, "W1").said("A01")?;
    let stated = Adt {
        admitted: NINE,
        ..at(TEN, "W1")
    }
    .said("A08")?;
    for order in [
        [recorded.clone(), stated.clone()],
        [stated.clone(), recorded.clone()],
    ] {
        let (record, _) = run(&order)?;
        assert_eq!(
            Some(Holds::Time(TimeSource::Stated)),
            holds(record.as_ref(), VisitField::Start)
        );
    }
    Ok(())
}

#[test]
fn a_transfer_and_its_cancel_set_the_place_they_name() -> Result<(), Box<dyn Error>> {
    let admitted = at(NINE, "W1").said("A01")?;
    let (_, plan) = run(&[admitted.clone(), at(TEN, "W2").said("A02")?])?;
    let Plan::Change { edits, .. } = &plan else {
        return Err(format!("a new version, got {plan:?}").into());
    };
    assert_eq!(Some(&Edit::Take), edits.get(&VisitField::Place));
    assert!(
        !edits.contains_key(&VisitField::Start),
        "a transfer says nothing of the admission"
    );
    let (_, plan) = run(&[
        admitted,
        at(TEN, "W2").said("A02")?,
        at(ELEVEN, "W1").said("A12")?,
    ])?;
    assert!(matches!(&plan, Plan::Change { edits, .. } if edits.contains_key(&VisitField::Place)));
    Ok(())
}

#[test]
fn an_older_transfer_that_arrives_late_moves_nobody() -> Result<(), Box<dyn Error>> {
    let messages = [
        at(NINE, "W1").said("A01")?,
        at(ELEVEN, "W3").said("A02")?,
        at(TEN, "W2").said("A02")?,
    ];
    let (_, plan) = run(&messages)?;
    assert_eq!(Plan::Superseded, plan);
    Ok(())
}

#[test]
fn a_cancelled_discharge_leaves_the_visit_open_in_either_order() -> Result<(), Box<dyn Error>> {
    let admitted = at(NINE, "W1").said("A01")?;
    let discharged = at(TEN, "W1").said("A03")?;
    let cancelled = at(ELEVEN, "W1").said("A13")?;
    for order in [
        [admitted.clone(), discharged.clone(), cancelled.clone()],
        [admitted.clone(), cancelled.clone(), discharged.clone()],
    ] {
        let (record, _) = run(&order)?;
        assert_eq!(
            Some(Holds::Nothing),
            holds(record.as_ref(), VisitField::End),
            "the visit has no end"
        );
    }
    let again = at(NOON, "W1").said("A03")?;
    for order in [
        [
            admitted.clone(),
            discharged.clone(),
            cancelled.clone(),
            again.clone(),
        ],
        [admitted, discharged, again, cancelled],
    ] {
        let (record, _) = run(&order)?;
        assert_eq!(
            Some(Holds::Time(TimeSource::Recorded)),
            holds(record.as_ref(), VisitField::End),
            "the second discharge stands"
        );
    }
    Ok(())
}

#[test]
fn a_stated_discharge_stays_when_a_later_message_names_none() -> Result<(), Box<dyn Error>> {
    let stated = Adt {
        discharged: TEN,
        ..at(TEN, "W1")
    }
    .said("A03")?;
    let (record, _) = run(&[
        at(NINE, "W1").said("A01")?,
        stated,
        at(NOON, "W1").said("A03")?,
    ])?;
    assert_eq!(
        Some(Holds::Time(TimeSource::Stated)),
        holds(record.as_ref(), VisitField::End)
    );
    Ok(())
}

#[test]
fn a_field_that_is_not_sent_stays_and_a_null_clears_it() -> Result<(), Box<dyn Error>> {
    let admitted = at(NINE, "W1").said("A01")?;
    let (_, plan) = run(&[admitted.clone(), at(TEN, "").said("A08")?])?;
    let Plan::Change { edits, .. } = &plan else {
        return Err(format!("the class is sent again, got {plan:?}").into());
    };
    assert!(!edits.contains_key(&VisitField::Place), "no place is sent");
    let (record, plan) = run(&[admitted, at(TEN, "\"\"").said("A08")?])?;
    assert!(
        matches!(&plan, Plan::Change { edits, .. } if edits.get(&VisitField::Place) == Some(&Edit::Clear))
    );
    assert_eq!(
        Some(Holds::Nothing),
        holds(record.as_ref(), VisitField::Place)
    );
    Ok(())
}

#[test]
fn a_cancelled_admission_is_withdrawn_and_stays_so() -> Result<(), Box<dyn Error>> {
    let admitted = at(NINE, "W1").said("A01")?;
    let cancelled = at(TEN, "W1").said("A11")?;
    let (record, plan) = run(&[admitted.clone(), cancelled.clone()])?;
    assert!(matches!(plan, Plan::Withdraw { .. }), "got {plan:?}");
    assert_eq!(
        Some(Standing::Cancelled),
        record.as_ref().map(|record| record.standing)
    );
    let (_, plan) = run(&[admitted.clone(), cancelled.clone(), cancelled.clone()])?;
    assert_eq!(Plan::Superseded, plan, "the cancel arrives twice");
    let (record, plan) = run(&[cancelled.clone(), admitted.clone()])?;
    assert_eq!(Plan::Superseded, plan, "the admission arrives after it");
    assert_eq!(
        Some(Standing::Cancelled),
        record.as_ref().map(|record| record.standing)
    );
    let (_, plan) = run(&[admitted, cancelled, at(ELEVEN, "W2").said("A01")?])?;
    assert!(
        matches!(plan, Plan::Open { .. }),
        "a new admission under the number is a new composition, got {plan:?}"
    );
    Ok(())
}

#[test]
fn a_cancel_of_a_visit_that_went_on_is_for_a_person() -> Result<(), Box<dyn Error>> {
    let (record, _) = run(&[at(NINE, "W1").said("A01")?, at(ELEVEN, "W2").said("A02")?])?;
    assert_eq!(
        Err(Refusal::ChangedSince),
        decide(record.as_ref(), &at(TEN, "W1").said("A11")?)
    );
    let (record, _) = run(&[at(NINE, "W1").said("A01")?, at(TEN, "W1").said("A11")?])?;
    assert_eq!(
        Err(Refusal::Cancelled),
        decide(record.as_ref(), &at(ELEVEN, "W2").said("A02")?)
    );
    Ok(())
}

#[test]
fn an_unknown_visit_opens_only_when_the_message_says_when_it_began() -> Result<(), Box<dyn Error>> {
    for event in ["A02", "A03", "A08", "A12", "A13"] {
        assert_eq!(
            Err(Refusal::Unknown),
            decide(None, &at(TEN, "W2").said(event)?),
            "{event}: EVN-2 is the time of this event and not of the admission"
        );
        let stated = Adt {
            admitted: NINE,
            ..at(TEN, "W2")
        }
        .said(event)?;
        assert!(
            matches!(decide(None, &stated)?, Plan::Open { .. }),
            "{event} states the admission"
        );
    }
    Ok(())
}

#[test]
fn the_time_a_message_was_made_orders_it_and_is_no_time_of_the_visit() -> Result<(), Box<dyn Error>>
{
    let said = at("", "W1").said("A01")?;
    assert_eq!("2026-03-01T23:59:00Z", said.at.to_string());
    assert_eq!(Err(Refusal::Unstarted), decide(None, &said));
    Ok(())
}

/// Returns what a discharge says of a death whose PID-29 is `at` and whose
/// PID-30 is `indicator`.
fn death(at: &str, indicator: &str) -> Result<Option<Edit>, Box<dyn Error>> {
    let text = [
        String::from(
            "MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTH|20260301235900+0000||ADT^A03|MSG-1|P|2.4",
        ),
        String::from("EVN|A03|202603011200"),
        format!(
            "PID|1||PAT-0002^^^NORTHHOSP^MR||Doe^Anna{}{at}|{indicator}",
            "|".repeat(24)
        ),
        String::from("PV1|1|I"),
    ]
    .join("\r");
    let decoded = decode::decode(text.as_bytes(), Charset::Ascii)?;
    let message = ferrobridge_hl7v2::parse::lex::lex(&decoded.text, decoded.charset)?.message;
    let mut said = said(&message, Trigger::Discharge, &Zones::of(&message, None))?;
    Ok(said.edits.remove(&VisitField::Death))
}

#[test]
fn a_death_has_its_time_or_none_and_is_taken_back() -> Result<(), Box<dyn Error>> {
    let timed = Some(Edit::Time {
        text: String::from("2026-03-01T08:00:00+00:00"),
        source: TimeSource::Stated,
    });
    assert_eq!(timed, death("20260301080000", "Y")?);
    assert_eq!(timed, death("20260301080000", "")?);
    assert_eq!(Some(Edit::Take), death("", "Y")?);
    assert_eq!(Some(Edit::Clear), death("20260301080000", "N")?);
    assert_eq!(Some(Edit::Clear), death("\"\"", "\"\"")?);
    assert_eq!(None, death("", "")?);
    Ok(())
}
