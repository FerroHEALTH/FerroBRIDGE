// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The order of the dosages of a record another application wrote.
//!
//! CKM `therapeutic_direction.v1` `at0057` orders the directions in time and
//! `dosage.v2` `at0164` the dosages of one direction within the day. R4 reads
//! different numbers of `Dosage.sequence` as one after another in time and one
//! number, or none, as taken together
//! (<https://hl7.org/fhir/R4/dosage-definitions.html>).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use core::error::Error;

use serde_json::Value;
use serde_json::json;

use crate::eu_mpd_timing::DIRECTION;
use crate::eu_mpd_timing::DOSAGE;
use crate::eu_mpd_timing::Way;
use crate::eu_mpd_timing::dosages_of;
use crate::eu_mpd_timing::dosed;
use crate::eu_mpd_timing::element;
use crate::eu_mpd_timing::is_of;
use crate::eu_mpd_timing::prescription;

/// A direction: its number, and the number of each of its dosages.
type Numbered<'a> = (Option<u32>, &'a [Option<u32>]);

/// A dosage as it goes out: its sequence and its text.
type Sent = (Option<u64>, Option<String>);

/// The number `value` at `node`.
fn count(node: &str, name: &str, value: u32) -> Value {
    element(
        node,
        name,
        json!({ "_type": "DV_COUNT", "magnitude": value }),
    )
}

/// The items of `cluster`.
fn items_of(cluster: &mut Value) -> Result<&mut Vec<Value>, &'static str> {
    cluster
        .get_mut("items")
        .and_then(Value::as_array_mut)
        .ok_or("the cluster has items")
}

/// Takes the cluster of `archetype` out of `items`.
fn taken(items: &mut Vec<Value>, archetype: &str) -> Result<Value, String> {
    items
        .iter()
        .position(|item| is_of(item, archetype))
        .map(|at| items.remove(at))
        .ok_or_else(|| format!("no {archetype}"))
}

/// The dosages of an order that holds `directions`.
fn sent(directions: &[Numbered<'_>]) -> Result<Vec<Sent>, Box<dyn Error>> {
    let way = Way::new()?;
    let mut record = way.stored(prescription(json!([dosed(json!({}))?]))?)?;
    let order = record
        .pointer_mut("/content/0/activities/0/description/items")
        .and_then(Value::as_array_mut)
        .ok_or("the order has items")?;
    let mut direction = taken(order, DIRECTION)?;
    let dosage = taken(items_of(&mut direction)?, DOSAGE)?;
    for (number, places) in directions {
        let mut one = direction.clone();
        let items = items_of(&mut one)?;
        items.extend(number.map(|number| count("at0057", "Direction sequence", number)));
        for place in *places {
            let mut dose = dosage.clone();
            items_of(&mut dose)?
                .extend(place.map(|place| count("at0164", "Dosage sequence", place)));
            items.push(dose);
        }
        order.push(one);
    }
    Ok(dosages_of(&way.read(record)?)
        .iter()
        .map(|dosage| {
            (
                dosage["sequence"].as_u64(),
                dosage["text"].as_str().map(str::to_owned),
            )
        })
        .collect())
}

/// The dosage `sequence` that says `text`.
fn says(sequence: Option<u64>, text: &str) -> Sent {
    (sequence, Some(text.to_owned()))
}

/// Levodopa at 08:00, 14:00 and 20:00 is one day, never three periods.
#[test]
fn the_dosages_of_one_day_have_no_order_in_time() -> Result<(), Box<dyn Error>> {
    let day = [Some(1), Some(2), Some(3)];
    assert_eq!(
        vec![
            says(None, "dosage 1 within the day"),
            says(None, "dosage 2 within the day"),
            says(None, "dosage 3 within the day"),
        ],
        sent(&[(None, &day)])?
    );
    assert_eq!(
        vec![
            says(
                Some(1),
                "dosage 1 within the day, of direction 1 of the order"
            ),
            says(
                Some(1),
                "dosage 2 within the day, of direction 1 of the order"
            ),
            says(
                Some(1),
                "dosage 3 within the day, of direction 1 of the order"
            ),
        ],
        sent(&[(Some(1), &day)])?
    );
    Ok(())
}

#[test]
fn a_course_of_directions_with_one_dosage_each_keeps_its_order() -> Result<(), Box<dyn Error>> {
    let course = vec![(Some(1), None), (Some(2), None), (Some(3), None)];
    assert_eq!(
        course,
        sent(&[(Some(1), &[None]), (Some(2), &[None]), (Some(3), &[None])])?,
        "the directions are numbered"
    );
    assert_eq!(
        course,
        sent(&[(None, &[Some(1)]), (None, &[Some(2)]), (None, &[Some(3)])])?,
        "a received course is stored so"
    );
    assert_eq!(
        vec![says(
            Some(2),
            "dosage 1 within the day, of direction 2 of the order"
        )],
        sent(&[(Some(2), &[Some(1)])])?
    );
    Ok(())
}

#[test]
fn directions_of_several_dosages_follow_each_other_only_when_numbered() -> Result<(), Box<dyn Error>>
{
    let day = [Some(1), Some(2)];
    assert_eq!(
        vec![
            says(
                Some(1),
                "dosage 1 within the day, of direction 1 of the order"
            ),
            says(
                Some(1),
                "dosage 2 within the day, of direction 1 of the order"
            ),
            says(
                Some(2),
                "dosage 1 within the day, of direction 2 of the order"
            ),
            says(
                Some(2),
                "dosage 2 within the day, of direction 2 of the order"
            ),
        ],
        sent(&[(Some(1), &day), (Some(2), &day)])?
    );
    let unordered = [
        says(
            None,
            "dosage 1 within the day; the order of the directions is not stated",
        ),
        says(
            None,
            "dosage 2 within the day; the order of the directions is not stated",
        ),
    ];
    assert_eq!(
        [unordered.clone(), unordered].concat(),
        sent(&[(None, &day), (None, &day)])?
    );
    Ok(())
}
