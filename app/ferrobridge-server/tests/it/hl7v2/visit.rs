// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What each ADT message states about its visit, and what it does to the
//! visit as the earlier messages left it, in every order of arrival
//! (HL7 v2.4 chapter 3).

use ferrobridge_hl7v2::decode::{self, Charset};
use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::Message;
use ferrobridge_server::hl7v2::visit::moments::time_items;
use ferrobridge_server::hl7v2::visit::plan::{
    Plan, Refusal, after_the_end, decide, keeps_its_start,
};
use ferrobridge_server::hl7v2::visit::read::{
    Edit, NoVisit, Said, Trigger, Unreadable, number, renumbered, said, trigger,
};
use ferrobridge_server::identity::placed::Issuer;
use ferrobridge_server::identity::visit::{Holds, Standing, TimeSource, VisitField, VisitRecord};
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use std::error::Error;

/// The sender of every message of this module.
const SENDER: (&str, &str) = ("ADMIT", "NORTHHOSP");

/// The fields of one ADT message a case sets.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Adt<'a> {
    /// MSH-7, when the message was made, a fixed time when a case does not say.
    pub(super) made: &'a str,
    /// EVN-2, when the event was recorded.
    recorded: &'a str,
    /// EVN-6, when it occurred.
    pub(super) occurred: &'a str,
    /// PV1-2, the patient class.
    class: &'a str,
    /// PV1-3, the place.
    place: &'a str,
    /// PV1-19, the visit number.
    number: &'a str,
    /// PV1-44, the admit time.
    pub(super) admitted: &'a str,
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
        let made = if self.made.is_empty() {
            "20260301235900+0000"
        } else {
            self.made
        };
        let text = [
            format!("MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTH|{made}||ADT^{event}|MSG-1|P|2.4"),
            format!("EVN|{event}|{}||||{}", self.recorded, self.occurred),
            String::from("PID|1||PAT-0002^^^NORTHHOSP^MR||Doe^Anna"),
            visit.join("|"),
        ]
        .join("\r");
        let decoded = decode::decode(text.as_bytes(), Charset::Ascii)?;
        Ok(ferrobridge_hl7v2::parse::lex::lex(&decoded.text, decoded.charset)?.message)
    }

    /// Returns what the message of trigger `event` states.
    pub(super) fn said(self, event: &str) -> Result<Said, Box<dyn Error>> {
        let message = self.message(event)?;
        let trigger = trigger(&message).ok_or("a visit trigger")?;
        Ok(said(&message, trigger, &Zones::of(&message, None))?)
    }
}

/// Returns a message recorded at `hour` on one day, its place `ward`.
pub(super) fn at<'a>(recorded: &'a str, ward: &'a str) -> Adt<'a> {
    Adt {
        recorded,
        place: ward,
        class: "I",
        number: "V-1",
        ..Adt::default()
    }
}

/// The hours the cases record their events at.
pub(super) const NINE: &str = "20260301090000+0000";
pub(super) const TEN: &str = "20260301100000+0000";
pub(super) const ELEVEN: &str = "20260301110000+0000";
pub(super) const NOON: &str = "20260301120000+0000";

/// Returns a message recorded at noon and made `made` seconds after it.
pub(super) fn made_at<'a>(made: &'a str, ward: &'a str) -> Adt<'a> {
    Adt {
        made,
        ..at(NOON, ward)
    }
}

/// Runs `messages` in order from a visit nobody knows, and returns the record
/// that stands with the plan of the last one.
pub(super) fn run(messages: &[Said]) -> Result<(Option<VisitRecord>, Plan), Box<dyn Error>> {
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
fn two_events_of_one_minute_are_ordered_by_when_their_messages_were_made()
-> Result<(), Box<dyn Error>> {
    let admitted = at(NINE, "W1").said("A01")?;
    let first = made_at("20260301120010+0000", "W1").said("A03")?;
    let cancel = made_at("20260301120020+0000", "W1").said("A13")?;
    let again = made_at("20260301120030+0000", "W1").said("A03")?;
    for order in [[&cancel, &again], [&again, &cancel]] {
        let (record, _) = run(&[
            admitted.clone(),
            first.clone(),
            order[0].clone(),
            order[1].clone(),
        ])?;
        let record = record.ok_or("the visit")?;
        assert!(record.times.end().is_some(), "the new discharge stands");
    }
    for order in [[&first, &cancel], [&cancel, &first]] {
        let (record, _) = run(&[admitted.clone(), order[0].clone(), order[1].clone()])?;
        let record = record.ok_or("the visit")?;
        assert!(record.times.end().is_none(), "the cancel stands");
    }
    Ok(())
}

#[test]
fn each_visit_trigger_is_read_and_no_other_message() -> Result<(), Box<dyn Error>> {
    for (event, expected) in [
        ("A01", Some(Trigger::Open)),
        ("A02", Some(Trigger::Transfer)),
        ("A03", Some(Trigger::Discharge)),
        ("A04", Some(Trigger::Open)),
        ("A05", None),
        ("A06", Some(Trigger::Reclass)),
        ("A07", Some(Trigger::Reclass)),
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
    // It is remembered, since a later cancel can take it or the newer one back.
    assert!(matches!(plan, Plan::Remember { .. }), "got {plan:?}");
    Ok(())
}

#[test]
fn a_visit_another_application_wrote_into_is_not_withdrawn() -> Result<(), Box<dyn Error>> {
    let version = |count: u32| -> Result<ObjectVersionId, Box<dyn Error>> {
        Ok(ObjectVersionId::new(format!(
            "8849182c-82ad-4088-a07f-48ead4180515::cdr.test::{count}"
        ))?)
    };
    let cancel = at(NOON, "W1").said("A11")?;
    for (stored, shared) in [([1, 2], false), ([1, 1], false), ([1, 3], true)] {
        let (record, _) = run(&[at(NINE, "W1").said("A01")?])?;
        let mut record = record.ok_or("the visit is known")?;
        for count in stored {
            record = record.rewritten(Some(&version(count)?));
        }
        let decided = decide(Some(&record), &cancel);
        assert_eq!(shared, decided == Err(Refusal::Shared), "{decided:?}");
    }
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

/// The times of `record`, its start and its end.
fn period(record: Option<&VisitRecord>) -> (Option<&str>, Option<&str>) {
    let text = |field| Some(record?.times.of(field)?.text.as_str());
    (text(VisitField::Start), text(VisitField::End))
}

/// Every order `messages` can arrive in.
fn orders(messages: &[Said]) -> Vec<Vec<Said>> {
    if messages.len() < 2 {
        return vec![messages.to_vec()];
    }
    let mut all = Vec::new();
    for first in 0..messages.len() {
        let mut rest = messages.to_vec();
        let head = rest.remove(first);
        for mut order in orders(&rest) {
            order.insert(0, head.clone());
            all.push(order);
        }
    }
    all
}

/// The hours as the visit holds them.
const AT_NINE: &str = "2026-03-01T09:00:00+00:00";
const AT_TEN: &str = "2026-03-01T10:00:00+00:00";
const AT_NOON: &str = "2026-03-01T12:00:00+00:00";

/// The hour of a second discharge.
const FIVE: &str = "20260301170000+0000";
const AT_FIVE: &str = "2026-03-01T17:00:00+00:00";

#[test]
fn an_admission_after_an_arrival_leaves_the_start_at_the_arrival() -> Result<(), Box<dyn Error>> {
    let arrived = at(TEN, "ED").said("A04")?;
    let recorded = at(NOON, "W1").said("A01")?;
    let occurred = Adt {
        occurred: ELEVEN,
        ..at(NOON, "W1")
    }
    .said("A01")?;
    for admitted in [recorded, occurred] {
        for order in orders(&[arrived.clone(), admitted]) {
            let (record, _) = run(&order)?;
            assert_eq!((Some(AT_TEN), None), period(record.as_ref()));
        }
    }
    Ok(())
}

#[test]
fn an_admission_sent_again_days_later_moves_no_start() -> Result<(), Box<dyn Error>> {
    let first = at(NINE, "W1").said("A01")?;
    let again = at("20260303090000+0000", "W1").said("A01")?;
    for order in orders(&[first, again]) {
        let (record, _) = run(&order)?;
        assert_eq!((Some(AT_NINE), None), period(record.as_ref()));
    }
    Ok(())
}

#[test]
fn a_better_source_corrects_the_start_and_the_end() -> Result<(), Box<dyn Error>> {
    let recorded = at(ELEVEN, "W1").said("A01")?;
    let occurred = Adt {
        occurred: TEN,
        ..at(NOON, "W1")
    }
    .said("A01")?;
    for order in orders(&[recorded.clone(), occurred]) {
        let (record, _) = run(&order)?;
        assert_eq!((Some(AT_TEN), None), period(record.as_ref()), "EVN-6");
    }
    let typed = at(NOON, "W1").said("A03")?;
    let happened = Adt {
        occurred: FIVE,
        ..at(FIVE, "W1")
    }
    .said("A03")?;
    for order in orders(&[typed, happened]) {
        let mut messages = vec![at(NINE, "W1").said("A01")?];
        messages.extend(order);
        let (record, _) = run(&messages)?;
        assert_eq!((Some(AT_NINE), Some(AT_FIVE)), period(record.as_ref()));
    }
    Ok(())
}

#[test]
fn a_second_discharge_without_a_time_moves_no_end() -> Result<(), Box<dyn Error>> {
    let admitted = at(NINE, "W1").said("A01")?;
    let first = at(NOON, "W1").said("A03")?;
    let second = at(FIVE, "W1").said("A03")?;
    for order in orders(&[admitted, first, second]) {
        if order.first().map(|said| said.trigger) != Some(Trigger::Open) {
            continue;
        }
        let (record, _) = run(&order)?;
        assert_eq!(
            (Some(AT_NINE), Some(AT_NOON)),
            period(record.as_ref()),
            "{order:?}"
        );
    }
    Ok(())
}

/// EVN-6 is when it happened, so another one is a correction.
#[test]
fn a_second_discharge_that_happened_at_another_time_corrects_the_first()
-> Result<(), Box<dyn Error>> {
    let discharged = |recorded, occurred| {
        Adt {
            occurred,
            ..at(recorded, "W1")
        }
        .said("A03")
    };
    let first = discharged(NOON, TEN)?;
    let corrected = discharged(FIVE, NOON)?;
    for order in orders(&[first.clone(), corrected]) {
        let mut messages = vec![at(NINE, "W1").said("A01")?];
        messages.extend(order);
        let (record, _) = run(&messages)?;
        assert_eq!((Some(AT_NINE), Some(AT_NOON)), period(record.as_ref()));
    }
    let resent = discharged(FIVE, TEN)?;
    let (record, plan) = run(&[at(NINE, "W1").said("A01")?, first, resent])?;
    assert_eq!((Some(AT_NINE), Some(AT_TEN)), period(record.as_ref()));
    assert_eq!(None, time_of(&plan, VisitField::End), "nothing to correct");
    Ok(())
}

#[test]
fn a_cancel_takes_back_the_discharges_before_it_and_none_after() -> Result<(), Box<dyn Error>> {
    let admitted = at(NINE, "W1").said("A01")?;
    let first = at(TEN, "W1").said("A03")?;
    let cancelled = at(ELEVEN, "W1").said("A13")?;
    let second = at(NOON, "W1").said("A03")?;
    for order in orders(&[first.clone(), cancelled.clone(), second.clone()]) {
        let mut messages = vec![admitted.clone()];
        messages.extend(order);
        let (record, _) = run(&messages)?;
        assert_eq!((Some(AT_NINE), Some(AT_NOON)), period(record.as_ref()));
    }
    let late = at(FIVE, "W1").said("A13")?;
    for order in orders(&[first, cancelled, second, late]) {
        let mut messages = vec![admitted.clone()];
        messages.extend(order);
        let (record, _) = run(&messages)?;
        assert_eq!((Some(AT_NINE), None), period(record.as_ref()));
    }
    Ok(())
}

#[test]
fn the_first_admission_again_after_the_end_changes_no_time_and_is_named()
-> Result<(), Box<dyn Error>> {
    let first = at(NINE, "W1").said("A01")?;
    let discharged = at(NOON, "W1").said("A03")?;
    let again = at(FIVE, "W1").said("A01")?;
    let (record, _) = run(&[first.clone(), discharged.clone()])?;
    let ended = record.ok_or("the visit is known")?;
    assert!(after_the_end(&ended, &again).is_some(), "a person looks");
    assert_eq!(None, after_the_end(&ended, &first), "it is the older one");
    let (record, _) = run(&[first.clone(), discharged.clone(), again.clone()])?;
    assert_eq!((Some(AT_NINE), Some(AT_NOON)), period(record.as_ref()));

    // The late copy alone says that the visit began after its end.
    let (record, _) = run(std::slice::from_ref(&again))?;
    assert_eq!(
        Err(Refusal::EndsBeforeStart),
        decide(record.as_ref(), &discharged)
    );
    let (record, _) = run(&[again, first, discharged])?;
    assert_eq!((Some(AT_NINE), Some(AT_NOON)), period(record.as_ref()));
    Ok(())
}

#[test]
fn a_patient_who_comes_back_after_the_end_is_for_a_person() -> Result<(), Box<dyn Error>> {
    let (record, _) = run(&[at(NINE, "W1").said("A01")?, at(TEN, "W1").said("A03")?])?;
    for (admitted, occurred) in [(NOON, ""), ("", NOON)] {
        for event in ["A01", "A04"] {
            let back = Adt {
                occurred,
                admitted,
                ..at(FIVE, "W2")
            }
            .said(event)?;
            assert_eq!(Err(Refusal::Ended), decide(record.as_ref(), &back));
        }
    }
    let earlier = Adt {
        occurred: NINE,
        ..at(FIVE, "W1")
    }
    .said("A01")?;
    assert!(
        decide(record.as_ref(), &earlier).is_ok(),
        "the first admission with its time"
    );
    Ok(())
}

#[test]
fn an_end_before_the_start_is_refused_and_a_day_alone_is_the_whole_day()
-> Result<(), Box<dyn Error>> {
    let admitted = Adt {
        admitted: NOON,
        ..at(NOON, "W1")
    }
    .said("A01")?;
    let (record, _) = run(std::slice::from_ref(&admitted))?;
    let ended = |discharged| {
        Adt {
            discharged,
            ..at(FIVE, "W1")
        }
        .said("A03")
    };
    assert_eq!(
        Err(Refusal::EndsBeforeStart),
        decide(record.as_ref(), &ended(TEN)?)
    );
    assert_eq!(
        Err(Refusal::EndsBeforeStart),
        decide(record.as_ref(), &ended("20260227")?)
    );
    assert!(decide(record.as_ref(), &ended("20260301")?).is_ok());
    let both = Adt {
        admitted: NOON,
        ..at(FIVE, "W1")
    };
    let both = Adt {
        discharged: TEN,
        ..both
    }
    .said("A03")?;
    assert_eq!(Err(Refusal::EndsBeforeStart), decide(None, &both));
    Ok(())
}

/// A04 in the emergency department, A06 to a ward, and an A07 back (#3247).
#[test]
fn an_admitted_outpatient_changes_class_and_ward_and_keeps_the_start() -> Result<(), Box<dyn Error>>
{
    let arrived = Adt {
        class: "E",
        ..at(NINE, "ED")
    };
    let admitted = Adt {
        admitted: TEN,
        ..at(TEN, "W1")
    };
    let released = Adt {
        class: "O",
        ..at(ELEVEN, "CLINIC")
    };
    let first = [arrived.said("A04")?, admitted.said("A06")?];
    let (record, plan) = run(&first)?;
    let Plan::Change { edits, .. } = plan else {
        return Err(format!("a change, not {plan:?}").into());
    };
    assert_eq!(Some(&Edit::Take), edits.get(&VisitField::Class));
    assert_eq!(Some(&Edit::Take), edits.get(&VisitField::Place));
    assert_eq!(None, edits.get(&VisitField::Start), "the visit goes on");
    let record = record.ok_or("the visit")?;
    assert!(keeps_its_start(&record, &admitted.said("A06")?));
    assert!(!keeps_its_start(&record, &at(TEN, "W1").said("A06")?));
    let (_, plan) = run(&[first[0].clone(), first[1].clone(), released.said("A07")?])?;
    let Plan::Change { edits, .. } = plan else {
        return Err(format!("a change, not {plan:?}").into());
    };
    assert_eq!(Some(&Edit::Take), edits.get(&VisitField::Class));
    Ok(())
}

#[test]
fn a_visit_that_gets_another_number_is_known_by_its_mrg() -> Result<(), Box<dyn Error>> {
    // MRG-3 is the prior account and MRG-5 the prior visit; the visit is V-1.
    for (prior, expected) in [
        ("MRG|PAT-0002||V-1", None),
        ("MRG|PAT-0002||V-0", Some(3)),
        ("MRG|PAT-0002||ACC-0||V-1", None),
        ("MRG|PAT-0002||||V-0", Some(5)),
        ("MRG|PAT-0002", None),
    ] {
        let text = format!(
            "MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTH|{NINE}||ADT^A06|MSG-1|P|2.4\rPID|1\r{prior}\rPV1|1|I{}V-1",
            "|".repeat(17)
        );
        let decoded = decode::decode(text.as_bytes(), Charset::Ascii)?;
        let message = ferrobridge_hl7v2::parse::lex::lex(&decoded.text, decoded.charset)?.message;
        assert_eq!(expected, renumbered(&message), "{prior}");
    }
    Ok(())
}
