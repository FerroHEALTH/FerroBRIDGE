// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The words for what the other side has no place for.
//!
//! No specification governs the words: our own design. The name of a day and
//! of an event comes from its R4 code system
//! (<https://hl7.org/fhir/R4/valueset-days-of-week.html>,
//! <https://hl7.org/fhir/R4/valueset-event-timing.html>).

use fhir_types::r4::codeable_concept::CodeableConcept;
use fhir_types::r4::dosage::Dosage;
use fhir_types::r4::primitives::Code;
use fhir_types::r4::primitives::Decimal;
use fhir_types::r4::primitives::PositiveInt;
use fhir_types::r4::timing::TimingRepeat;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_duration::DvDuration;
use serde_json::Value;

use crate::engine::library::directions::DIRECTIONS;
use crate::engine::library::duration;
use crate::engine::library::duration::TimeUnit;

/// What stands between two things said.
pub(super) const AND: &str = "; ";

/// Each day of the week: its R4 code, the code of `timing_nondaily.v1`
/// `at0003`, and its name.
pub(super) const DAYS: [(&str, &str, &str); 7] = [
    ("mon", "at0007", "Monday"),
    ("tue", "at0008", "Tuesday"),
    ("wed", "at0016", "Wednesday"),
    ("thu", "at0017", "Thursday"),
    ("fri", "at0018", "Friday"),
    ("sat", "at0019", "Saturday"),
    ("sun", "at0020", "Sunday"),
];

/// Each event of the R4 value set `event-timing`: its code and what its
/// display says, or its definition where the display repeats the code.
const EVENTS: [(&str, &str); 26] = [
    ("MORN", "in the morning"),
    ("MORN.early", "in the early morning"),
    ("MORN.late", "in the late morning"),
    ("NOON", "around noon"),
    ("AFT", "in the afternoon"),
    ("AFT.early", "in the early afternoon"),
    ("AFT.late", "in the late afternoon"),
    ("EVE", "in the evening"),
    ("EVE.early", "in the early evening"),
    ("EVE.late", "in the late evening"),
    ("NIGHT", "during the night"),
    ("PHS", "after going to sleep"),
    ("HS", "before going to sleep"),
    ("WAKE", "after waking up"),
    ("C", "with a meal"),
    ("CM", "at breakfast"),
    ("CD", "at lunch"),
    ("CV", "at dinner"),
    ("AC", "before a meal"),
    ("ACM", "before breakfast"),
    ("ACD", "before lunch"),
    ("ACV", "before dinner"),
    ("PC", "after a meal"),
    ("PCM", "after breakfast"),
    ("PCD", "after lunch"),
    ("PCV", "after dinner"),
];

/// Returns `text` with each of `said` after it, `None` when there is nothing to
/// say.
///
/// What `text` holds already as a whole part is not said again, so a text that
/// went out and came back does not grow. A piece of a longer part is no such
/// part: "at most 1 g per 1 dose" does not say "at most 1 g per 1 d".
pub(super) fn beside(text: Option<String>, said: Vec<String>) -> Option<String> {
    let mut whole: Vec<String> = text.into_iter().collect();
    for more in said {
        if !whole.iter().any(|held| holds(held, &more)) {
            whole.push(more);
        }
    }
    (!whole.is_empty()).then(|| whole.join(AND))
}

/// Whether `text` holds `part` whole: as it stands, or between the signs that
/// part one thing said from the next.
fn holds(text: &str, part: &str) -> bool {
    format!("{AND}{text}{AND}").contains(&format!("{AND}{part}{AND}"))
}

/// Returns the text of a concept, or else the display or the code of each of
/// its codings.
pub(super) fn concept(concept: &CodeableConcept) -> String {
    if let Some(text) = concept.text.as_ref().and_then(|text| text.value.clone()) {
        return text;
    }
    let codings: Vec<String> = concept
        .coding
        .iter()
        .filter_map(|coding| {
            let display = coding.display.as_ref().and_then(|held| held.value.clone());
            display.or_else(|| coding.code.as_ref()?.value.clone())
        })
        .collect();
    codings.join(", ")
}

/// Says in `beside` where and by which method the medicine is given, and each
/// instruction.
pub(super) fn instructions(dosage: &Dosage, beside: &mut Vec<String>) {
    let named = |label: &str, held: Option<&CodeableConcept>| {
        held.map(concept)
            .filter(|held| !held.is_empty())
            .map(|held| format!("{label}: {held}"))
    };
    beside.extend(named("site", dosage.site.as_ref()));
    beside.extend(named("method", dosage.method.as_ref()));
    beside.extend(
        dosage
            .additional_instruction
            .iter()
            .map(concept)
            .filter(|held| !held.is_empty()),
    );
    beside.extend(
        dosage
            .patient_instruction
            .as_ref()
            .and_then(|held| held.value.clone()),
    );
}

/// Says a `Timing.repeat` whole, its bounds left out, each part on its own.
pub(super) fn repeat(repeat: &TimingRepeat) -> Vec<String> {
    let mut said = Vec::new();
    if repeat.frequency.is_some() || repeat.frequency_max.is_some() || repeat.period.is_some() {
        said.push(often(repeat));
    }
    let times: Vec<&str> = repeat
        .time_of_day
        .iter()
        .filter_map(|time| time.value.as_deref())
        .collect();
    if !times.is_empty() {
        said.push(format!("at {}", times.join(", ")));
    }
    if !repeat.day_of_week.is_empty() {
        let days: Vec<&str> = codes(&repeat.day_of_week)
            .map(|code| {
                DAYS.iter()
                    .find(|(held, _, _)| *held == code)
                    .map_or(code, |(_, _, name)| *name)
            })
            .collect();
        said.push(format!("on {}", days.join(", ")));
    }
    if !repeat.when.is_empty() {
        // NOTE: R4 Timing.repeat.offset is "the number of minutes from the event", and the event
        // says before or after.
        let offset = repeat
            .offset
            .as_ref()
            .and_then(|offset| offset.value)
            .map_or_default(|minutes| format!("{minutes} min "));
        let events: Vec<String> = codes(&repeat.when)
            .map(|code| {
                let name = EVENTS
                    .iter()
                    .find(|(held, _)| *held == code)
                    .map_or(code, |(_, name)| *name);
                format!("{offset}{name}")
            })
            .collect();
        said.push(events.join(", "));
    }
    if let Some(takes) = amount(repeat.duration.as_ref()) {
        said.push(format!(
            "over {} {}",
            range(takes, amount(repeat.duration_max.as_ref())),
            code_of(repeat.duration_unit.as_ref()).unwrap_or_default()
        ));
    }
    if let Some(times) = count(repeat.count.as_ref()) {
        said.push(format!(
            "{} times in all",
            range(&times, count(repeat.count_max.as_ref()).as_deref())
        ));
    }
    said
}

/// Says how often `repeat` occurs: `once a week`, `3 times per 1 d`,
/// `every 6 h`.
///
/// Of a number that is only said to be unknown it says that, beside what is known.
pub(super) fn often(repeat: &TimingRepeat) -> String {
    let is_unknown = |held: Option<&PositiveInt>| held.is_some_and(|held| held.value.is_none());
    if is_unknown(repeat.frequency_max.as_ref()) {
        let least = often(&TimingRepeat {
            frequency_max: None,
            ..repeat.clone()
        });
        return format!("{least}, how often at most is not stated");
    }
    let times = count(repeat.frequency.as_ref());
    let most = count(repeat.frequency_max.as_ref());
    let unit = code_of(repeat.period_unit.as_ref()).unwrap_or_default();
    let period = amount(repeat.period.as_ref())
        .map(|period| range(period, amount(repeat.period_max.as_ref())));
    if is_unknown(repeat.frequency.as_ref()) {
        let most = most.map(|most| format!("at most {most} times"));
        let per = period.map(|period| format!("per {period} {unit}"));
        let known: Vec<String> = most.into_iter().chain(per).collect();
        return if known.is_empty() {
            String::from("how often is not stated")
        } else {
            format!("{}, how many times is not stated", known.join(" "))
        };
    }
    let once = times.as_deref().is_none_or(|times| times == "1") && most.is_none();
    match period {
        Some(period) if once && period != "1" => format!("every {period} {unit}"),
        Some(_) if once => TimeUnit::from_ucum(unit).map_or_else(
            || format!("once per 1 {unit}"),
            |unit| once_a(unit).to_owned(),
        ),
        Some(period) => format!(
            "{} times per {period} {unit}",
            range(times.as_deref().unwrap_or("1"), most.as_deref())
        ),
        None => format!(
            "{} times",
            range(times.as_deref().unwrap_or("1"), most.as_deref())
        ),
    }
}

/// Says that something occurs once in each `unit`.
const fn once_a(unit: TimeUnit) -> &'static str {
    match unit {
        TimeUnit::Second => "once a second",
        TimeUnit::Minute => "once a minute",
        TimeUnit::Hour => "once an hour",
        TimeUnit::Day => "once a day",
        TimeUnit::Week => "once a week",
        TimeUnit::Month => "once a month",
        TimeUnit::Year => "once a year",
    }
}

/// Says one node of a cluster under its name, a cluster with each node in it.
pub(super) fn node(node: &Value) -> String {
    let name = node
        .pointer("/name/value")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let inside = node.get("items").and_then(Value::as_array);
    let Some(inside) = inside else {
        return format!("{name}: {}", value(node.get("value")));
    };
    let parts: Vec<String> = inside.iter().map(self::node).collect();
    format!("{name} ({})", parts.join(", "))
}

/// Says one openEHR data value in canonical JSON.
pub(super) fn value(held: Option<&Value>) -> String {
    let Some(held) = held else {
        return String::from("not stated");
    };
    let text = |member: &str| held.get(member).map_or_default(plain);
    if held.get("lower").is_some() || held.get("upper").is_some() {
        return match (held.get("lower"), held.get("upper")) {
            (Some(lower), Some(upper)) => {
                format!("{} to {}", value(Some(lower)), value(Some(upper)))
            }
            (Some(lower), None) => format!("at least {}", value(Some(lower))),
            (_, upper) => format!("at most {}", value(upper)),
        };
    }
    if held.get("units").is_some() {
        return format!("{} {}", text("magnitude"), text("units"));
    }
    if held.get("magnitude").is_some() {
        return text("magnitude");
    }
    let said = text("value");
    if said.starts_with('P') {
        return iso(&said);
    }
    said
}

/// Says an ISO 8601 duration as an amount of one unit of time, or as it
/// stands when R4 has no unit for it.
fn iso(text: &str) -> String {
    let held = DvDuration {
        normal_status: None,
        normal_range: None,
        other_reference_ranges: None,
        magnitude_status: None,
        accuracy: None,
        accuracy_is_percent: None,
        value: text.to_owned(),
    };
    // NOTE: the answer of a refusal is that one unit cannot say it, so it stands as written.
    duration::from_iso(DIRECTIONS, &held).map_or_else(
        |_| text.to_owned(),
        |(amount, unit)| format!("{amount} {}", unit.ucum()),
    )
}

/// Returns a JSON text as it is and a number without an empty fraction.
fn plain(held: &Value) -> String {
    match held {
        Value::String(text) => text.clone(),
        other => {
            let text = other.to_string();
            text.strip_suffix(".0").unwrap_or(&text).to_owned()
        }
    }
}

/// Returns `lower`, or `lower to upper` when there is an upper bound.
pub(super) fn range(lower: &str, upper: Option<&str>) -> String {
    upper.map_or_else(|| lower.to_owned(), |upper| format!("{lower} to {upper}"))
}

/// Returns the plain text of a decimal.
pub(super) fn amount(held: Option<&Decimal>) -> Option<&str> {
    held?.value.as_deref()
}

/// Returns the text of a count.
fn count(held: Option<&PositiveInt>) -> Option<String> {
    held?.value.map(|value| value.to_string())
}

/// Returns the text of a code.
pub(super) fn code_of(held: Option<&Code>) -> Option<&str> {
    held?.value.as_deref()
}

/// Returns the text of each code.
pub(super) fn codes(held: &[Code]) -> impl Iterator<Item = &str> {
    held.iter().filter_map(|code| code.value.as_deref())
}
