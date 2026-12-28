// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the record says of a visit of the emergency department that becomes an admission
//! (A06), in every order its messages can arrive in: its start, class, place, time of
//! admission and end (HL7 v2.5.1 §3.3.6). What the messages mean together is our own design.

use std::collections::BTreeMap;
use std::error::Error;

use ferrobridge_server::hl7v2::visit::moments::time_items;
use ferrobridge_server::hl7v2::visit::places::{Differs, differs};
use ferrobridge_server::hl7v2::visit::plan::{Plan, Refusal, decide, keeps_its_start};
use ferrobridge_server::hl7v2::visit::read::{Edit, Said};
use ferrobridge_server::identity::placed::Digest;
use ferrobridge_server::identity::visit::{Standing, VisitField, VisitRecord};

use super::visit::{Adt, orders, run};

/// One message: its event, when it was recorded (EVN-2) and happened (EVN-6), its class and
/// place, and its PV1-44 and PV1-45, each time an hour and a minute of one day.
type Sent = (
    &'static str,
    (&'static str, &'static str),
    (&'static str, &'static str),
    (&'static str, &'static str),
);

/// What the record says of a visit: its start, class, place, time of admission and end.
type Stay = [&'static str; 5];

const ARRIVED: Sent = ("A04", ("0900", ""), ("E", "ED"), ("", ""));
const ADMITTED: Sent = ("A06", ("1000", ""), ("I", "W1"), ("1000", ""));
const MOVED: Sent = ("A02", ("1100", ""), ("I", "W2"), ("1000", ""));
const UPDATED: Sent = ("A08", ("1200", ""), ("I", "W2"), ("1000", ""));
const DISCHARGED: Sent = ("A03", ("1700", ""), ("I", "W2"), ("1000", ""));
const CANCELLED: Sent = ("A11", ("1200", ""), ("I", "W1"), ("", ""));

/// The orders of arrival whose messages all are taken, each with what the record says.
const TAKEN: [(&str, &[Sent], Stay); 11] = [
    (
        "1: each in its turn",
        &[ARRIVED, ADMITTED, MOVED, UPDATED, DISCHARGED],
        ["0900", "I", "W2", "1000", "1700"],
    ),
    (
        "2: the arrival last",
        &[ADMITTED, MOVED, UPDATED, DISCHARGED, ARRIVED],
        ["0900", "I", "W2", "1000", "1700"],
    ),
    (
        "3: the discharge first and the admission last",
        &[DISCHARGED, ARRIVED, MOVED, ADMITTED],
        ["0900", "I", "W2", "1000", "1700"],
    ),
    (
        "4: an A06 without PV1-44",
        &[ARRIVED, ("A06", ("1000", ""), ("I", "W1"), ("", "")), MOVED],
        ["0900", "I", "W2", "1000", ""],
    ),
    (
        "5: all entered after a downtime",
        &[
            ("A04", ("1800", ""), ("E", "ED"), ("", "")),
            ("A06", ("1801", ""), ("I", "W1"), ("1000", "")),
            ("A03", ("1802", ""), ("I", "W1"), ("1000", "1600")),
        ],
        ["1000", "I", "W1", "1000", "1600"],
    ),
    (
        "6: a corrected time of admission",
        &[
            ARRIVED,
            ADMITTED,
            ("A08", ("1200", ""), ("I", "W1"), ("1015", "")),
        ],
        ["0900", "I", "W1", "1015", ""],
    ),
    (
        "7: a transfer of before the admission, entered after it",
        &[
            ARRIVED,
            ADMITTED,
            ("A02", ("1005", "0930"), ("I", "OBS"), ("", "")),
        ],
        ["0900", "I", "W1", "1000", ""],
    ),
    (
        "8: the cancel of such a transfer",
        &[
            ARRIVED,
            ("A02", ("0930", ""), ("E", "OBS"), ("", "")),
            ADMITTED,
            ("A12", ("1005", "0930"), ("I", "ED"), ("", "")),
        ],
        ["0900", "I", "W1", "1000", ""],
    ),
    (
        "9: the cancel of a transfer of after the admission",
        &[
            ARRIVED,
            ADMITTED,
            MOVED,
            ("A12", ("1200", ""), ("I", "W1"), ("", "")),
        ],
        ["0900", "I", "W1", "1000", ""],
    ),
    (
        "10: the admission and the arrival again",
        &[
            ARRIVED,
            ADMITTED,
            ("A06", ("1020", ""), ("I", "W1"), ("1000", "")),
            ("A04", ("1030", ""), ("I", "ED"), ("", "")),
        ],
        ["0900", "I", "W1", "1000", ""],
    ),
    (
        "11: a discharge, its cancel and the discharge again",
        &[
            ARRIVED,
            ADMITTED,
            ("A03", ("1700", ""), ("I", "W1"), ("", "")),
            ("A13", ("1730", ""), ("I", "W1"), ("", "")),
            ("A03", ("1700", ""), ("I", "W1"), ("", "")),
        ],
        ["0900", "I", "W1", "1000", ""],
    ),
];

/// Returns what `sent` says.
fn said(
    (event, (recorded, occurred), (class, place), (admitted, discharged)): Sent,
) -> Result<Said, Box<dyn Error>> {
    let at = |hour: &str| match hour {
        "" => String::new(),
        hour => format!("20260301{hour}00+0000"),
    };
    let (recorded, occurred) = (at(recorded), at(occurred));
    let (admitted, discharged) = (at(admitted), at(discharged));
    Adt {
        recorded: &recorded,
        occurred: &occurred,
        class,
        place,
        number: "V-1",
        admitted: &admitted,
        discharged: &discharged,
        ..Adt::default()
    }
    .said(event)
}

/// Returns what each of `sent` says.
fn all(sent: &[Sent]) -> Result<Vec<Said>, Box<dyn Error>> {
    sent.iter().copied().map(said).collect()
}

/// The parts of the composition of a visit, as the plans of its messages write them.
#[derive(Debug, Default, PartialEq, Eq)]
struct Shown {
    start: Option<String>,
    end: Option<String>,
    class: Option<&'static str>,
    ward: Option<Digest>,
}

/// Returns what the composition and the bridge hold after `messages`, each with the class it
/// names. Every one of them is taken.
fn after(
    messages: &[(Said, &'static str)],
) -> Result<(Shown, Option<VisitRecord>), Box<dyn Error>> {
    let mut shown = Shown::default();
    let mut record = None;
    for (said, class) in messages {
        let (edits, next) = match decide(record.as_ref(), said)? {
            Plan::Open { edits, next } | Plan::Change { edits, next } => (edits, next),
            Plan::Remember { next } => (BTreeMap::new(), next),
            Plan::Withdraw { next } => {
                shown = Shown::default();
                (BTreeMap::new(), next)
            }
            Plan::Superseded => continue,
        };
        for (field, edit) in edits {
            let time = match &edit {
                Edit::Time { text, .. } => Some(text.clone()),
                Edit::Take | Edit::Clear => None,
            };
            match field {
                VisitField::Start => shown.start = time,
                VisitField::End => shown.end = time,
                VisitField::Class => shown.class = Some(class),
                VisitField::Place => {
                    shown.ward = said.ward.clone().filter(|_| edit == Edit::Take);
                }
                _ => {}
            }
        }
        record = Some(next);
    }
    Ok((shown, record))
}

/// Asserts that the composition and the bridge hold `stay` after `messages`.
fn holds(name: &str, messages: &[(Said, &'static str)], stay: Stay) -> Result<(), Box<dyn Error>> {
    let [start, class, ward, admission, end] = stay;
    let time = |hour: &str| {
        let (hour, minute) = hour.split_at_checked(2)?;
        Some(format!("2026-03-01T{hour}:{minute}:00+00:00"))
    };
    let expected = Shown {
        start: time(start),
        end: time(end),
        class: Some(class),
        ward: Some(Digest::of(ward.as_bytes())),
    };
    let (shown, record) = after(messages)?;
    assert_eq!(expected, shown, "{name}: {messages:?}");
    let record = record.ok_or("the visit")?;
    let admitted = record.times.admission().map(|one| one.text.clone());
    assert_eq!(time(admission), admitted, "{name}: {messages:?}");
    assert_eq!(None, record.places.outdated, "{name}: {messages:?}");
    Ok(())
}

/// Returns each of `sent` with the class it names.
fn classed(sent: &[Sent]) -> Result<Vec<(Said, &'static str)>, Box<dyn Error>> {
    let mut messages = Vec::new();
    for one in sent {
        let (_, _, (class, _), _) = *one;
        messages.push((said(*one)?, class));
    }
    Ok(messages)
}

/// Asserts that every order `sent` can arrive in gives `stay`, and returns how many there are.
/// One whose first message does not say when the visit began is none: it is refused.
fn in_every_order(name: &str, sent: &[Sent], stay: Stay) -> Result<usize, Box<dyn Error>> {
    let messages = classed(sent)?;
    let mut taken = 0;
    for order in orders(&all(sent)?) {
        if order.first().map(|first| decide(None, first)) == Some(Err(Refusal::Unknown)) {
            continue;
        }
        let known = |said: &Said| messages.iter().find(|one| one.0 == *said).cloned();
        let order: Option<Vec<_>> = order.iter().map(known).collect();
        holds(name, &order.ok_or("a message of the order")?, stay)?;
        taken += 1;
    }
    Ok(taken)
}

#[test]
fn each_order_gives_the_start_the_class_the_place_the_admission_and_the_end()
-> Result<(), Box<dyn Error>> {
    for (name, sent, stay) in TAKEN {
        holds(name, &classed(sent)?, stay)?;
    }
    Ok(())
}

#[test]
fn every_order_of_arrival_gives_the_same_record() -> Result<(), Box<dyn Error>> {
    for (name, sent, stay) in TAKEN {
        assert!(in_every_order(name, sent, stay)? > 1, "{name}");
    }
    Ok(())
}

/// Orders 12 to 14: the cancel of a visit in which the patient was admitted. What stands
/// hangs on the order of arrival there, since a deleted visit cannot come back by itself, so
/// a person hears of it.
#[test]
fn a_cancel_and_an_admission_are_never_lost_without_a_word() -> Result<(), Box<dyn Error>> {
    let released: Sent = ("A07", ("1030", ""), ("O", "ED"), ("", ""));
    // 12: the visit stands as it was.
    let stands = classed(&[ARRIVED, ADMITTED])?;
    holds("12", &stands, ["0900", "I", "W1", "1000", ""])?;
    let (_, record) = after(&stands)?;
    let cancelled = said(CANCELLED)?;
    assert_eq!(
        Err(Refusal::AdmittedSince),
        decide(record.as_ref(), &cancelled)
    );
    // 13: an A07 took the admission back, in either order of the two.
    for order in [[ADMITTED, released], [released, ADMITTED]] {
        let (record, plan) = run(&all(&[ARRIVED, order[0], order[1], CANCELLED])?)?;
        assert!(matches!(plan, Plan::Withdraw { .. }), "{plan:?}");
        let standing = record.map(|record| record.standing);
        assert_eq!(Some(Standing::Cancelled), standing);
    }
    // 14: the admission arrives after the cancel of the arrival.
    let (record, _) = run(&all(&[ARRIVED, CANCELLED])?)?;
    assert_eq!(
        Err(Refusal::AdmittedSince),
        decide(record.as_ref(), &said(ADMITTED)?)
    );
    Ok(())
}

/// Nothing says when the patient came, so the start gives way to any earlier moment they
/// were in the house, the end among them.
#[test]
fn a_start_nobody_said_refuses_no_end() -> Result<(), Box<dyn Error>> {
    let entered: Sent = ("A06", ("1000", ""), ("I", "W1"), ("", ""));
    let ended: Sent = ("A03", ("1100", ""), ("I", "W1"), ("", "0930"));
    let seen: Sent = ("A08", ("0920", ""), ("E", "ED"), ("", ""));
    for (sent, stay) in [
        ([entered, ended], ["0930", "I", "W1", "1000", "0930"]),
        ([entered, seen], ["0920", "I", "W1", "1000", ""]),
    ] {
        assert_eq!(1, in_every_order("no arrival", &sent, stay)?);
    }
    Ok(())
}

/// The A06 comes minutes after the time of admission the other messages state, and a sender
/// can repeat the time of the arrival instead.
#[test]
fn a_time_of_the_visit_is_an_admission_or_an_arrival_by_its_message() -> Result<(), Box<dyn Error>>
{
    let entered: Sent = ("A06", ("1005", ""), ("I", "W1"), ("", ""));
    let arrived: Sent = ("A04", ("0900", ""), ("E", "ED"), ("0845", ""));
    let repeated: Sent = ("A02", ("1100", ""), ("I", "W2"), ("0845", ""));
    let released: Sent = ("A07", ("1300", ""), ("O", "ED"), ("1300", ""));
    for (sent, stay) in [
        ([ARRIVED, entered, MOVED], ["0900", "I", "W2", "1000", ""]),
        (
            [arrived, entered, repeated],
            ["0845", "I", "W2", "1005", ""],
        ),
        (
            [ARRIVED, ADMITTED, released],
            ["0900", "O", "ED", "1000", ""],
        ),
    ] {
        assert!(in_every_order("a time stated", &sent, stay)? > 1);
    }
    Ok(())
}

#[test]
fn the_time_of_admission_stands_beside_the_parts_of_the_visit() -> Result<(), Box<dyn Error>> {
    let corrected: Sent = ("A08", ("1200", ""), ("", ""), ("1015", ""));
    let messages = all(&[ARRIVED, ADMITTED, corrected])?;
    let (record, plan) = run(&messages)?;
    assert!(
        matches!(plan, Plan::Change { .. }),
        "a version names the new time: {plan:?}"
    );
    let record = record.ok_or("the visit")?;
    let items = time_items(&record, None);
    let named: Vec<(&str, &str)> = items
        .iter()
        .map(|item| (item.kind.as_str(), item.id.as_str()))
        .collect();
    let admission = [
        ("visit-admitted-since", "2026-03-01T10:15:00+00:00"),
        ("visit-admitted-since-read-from", "PV1-44"),
    ];
    for one in admission {
        assert!(named.contains(&one), "{one:?} in {named:?}");
    }
    let last = messages.last().ok_or("a message")?;
    assert!(keeps_its_start(&record, last), "the sender is told");
    Ok(())
}

/// The late arrival shows that the A01 was the admission itself, and does not name its
/// place: the record keeps the one it shows until a message names the other.
#[test]
fn a_place_no_message_at_hand_names_is_told_until_one_does() -> Result<(), Box<dyn Error>> {
    let messages = all(&[
        ("A08", ("1200", ""), ("I", "W5"), ("0900", "")),
        ("A01", ("1500", ""), ("I", "W1"), ("0900", "")),
        ("A04", ("0900", ""), ("E", "ED"), ("0900", "")),
    ])?;
    let [first, again, late] = messages.as_slice() else {
        return Err("three messages".into());
    };
    let (held, _) = run(&[first.clone(), again.clone()])?;
    let (record, _) = run(&messages)?;
    let shown = Some(Digest::of(b"W5"));
    assert_eq!(shown, record.clone().and_then(|one| one.places.outdated));
    let told = differs(held.as_ref(), late, record.as_ref());
    assert_eq!(Some(Differs::Outdated), told);
    let named = said(("A08", ("1600", ""), ("I", "W1"), ("", "")))?;
    let Plan::Change { edits, next } = decide(record.as_ref(), &named)? else {
        return Err("a change".into());
    };
    assert_eq!(Some(&Edit::Take), edits.get(&VisitField::Place));
    assert_eq!(None, next.places.outdated);
    assert_eq!(None, differs(record.as_ref(), &named, Some(&next)));
    Ok(())
}
