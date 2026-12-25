// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The function between a whole R4 `Timing` and the timing of a dosage.
//!
//! openEHR keeps the timing of one dosage in three places: the pattern of a
//! day in `openEHR-EHR-CLUSTER.timing_daily.v1`, the pattern of repetition
//! beside the dosage in `openEHR-EHR-CLUSTER.timing_nondaily.v1`, and how
//! long one dose takes on the dosage itself
//! (`openEHR-EHR-CLUSTER.dosage.v2`, `at0102`). R4 has one element for them.
//! `concept-mappings.adoc` §Programmed mappings names a function
//! `timingToDaily_NonDaily` for this and leaves what it does to the engine.
//!
//! A part that has a place is carried there. A part that has none is said in
//! words, in the timing description (`at0027`) going in and in
//! `Timing.code.text` coming out ("or just text in code.text",
//! <https://hl7.org/fhir/R4/datatypes-definitions.html#Timing.code>), so a
//! dose is never given without the rhythm that belongs to it. No
//! specification defines the function: our own design.

use fhir_types::codec::Value;
use fhir_types::r4::codeable_concept::CodeableConcept;
use fhir_types::r4::primitives;
use fhir_types::r4::primitives::Code;
use fhir_types::r4::primitives::Decimal;
use fhir_types::r4::primitives::PositiveInt;
use fhir_types::r4::timing::Timing;
use fhir_types::r4::timing::TimingRepeat;
use fhir_types::r4::timing::TimingRepeatBounds;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_duration::DvDuration;
use openehr_rm::v1_2::data_types::text::dv_text::DvTextData;

use crate::engine::library::daily;
use crate::engine::library::datum;
use crate::engine::library::decode;
use crate::engine::library::duration;
use crate::engine::library::duration::TimeUnit;
use crate::engine::library::encode;
use crate::engine::library::port_value;
use crate::engine::traverse::functions::Datum;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// The name of the function anchored at the daily timing of a dosage.
pub const RHYTHM: &str = "timingToDaily_NonDaily";

/// The name of the function anchored at a dosage with no daily timing.
pub const RHYTHM_OF_DOSAGE: &str = "timingToDaily_NonDaily_dosage";

/// The words of the daily timing, its `at0027`.
const WORDS: &str = "items[at0027]";

/// The administration duration of the dosage above the daily timing.
const TAKES: &str = "../items[at0102]";

/// The repetition interval beside the dosage above the daily timing.
const EVERY: &str = "../../items[openEHR-EHR-CLUSTER.timing_nondaily.v1]/items[at0002]";

/// The administration duration, from the dosage.
const DOSAGE_TAKES: &str = "items[at0102]";

/// The repetition interval, from the dosage.
const DOSAGE_EVERY: &str = "../items[openEHR-EHR-CLUSTER.timing_nondaily.v1]/items[at0002]";

/// The ports of [`RHYTHM`].
pub const PORTS: &[&str] = &[
    "items[at0003]",
    "items[at0014]",
    "items[at0004]",
    WORDS,
    TAKES,
    EVERY,
];

/// The ports of [`RHYTHM_OF_DOSAGE`].
pub const DOSAGE_PORTS: &[&str] = &[DOSAGE_TAKES, DOSAGE_EVERY];

/// The class of a duration.
const DV_DURATION: &str = "DV_DURATION";

/// What stands between two parts said in words.
const AND: &str = "; ";

/// Writes a `Timing` as the daily timing, the repetition interval and the
/// administration duration, and as words what has no place in them.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when the element is no `Timing`, and when a
/// time of day is no `DV_TIME`.
pub fn to_openehr(element: &Value) -> Result<Ports, MappingCodeError> {
    let timing: Timing = decode(RHYTHM, "Timing", element)?;
    let mut words: Vec<String> = Vec::new();
    if let Some(ref code) = timing.code {
        words.extend(named(code));
    }
    words.extend(timing.event.iter().filter_map(|event| {
        let at = event.value.as_ref()?;
        Some(format!("at {at}"))
    }));
    let mut ports = Ports::new();
    if let Some(ref repeat) = timing.repeat {
        ports = rhythm(repeat, &mut words)?;
        if let Some(takes) = takes(repeat, &mut words) {
            ports = ports.with(TAKES, datum(DV_DURATION, &takes));
        }
        words.extend(unplaced(repeat));
    }
    if !words.is_empty() {
        let said = DvTextData {
            value: words.join(AND),
            hyperlink: None,
            formatting: None,
            mappings: None,
            language: None,
            encoding: None,
        };
        ports = ports.with(WORDS, datum("DV_TEXT", &said));
    }
    Ok(ports)
}

/// Returns the ports how often `repeat` occurs and its times of day write,
/// adding to `words` a rhythm neither archetype holds.
fn rhythm(repeat: &TimingRepeat, words: &mut Vec<String>) -> Result<Ports, MappingCodeError> {
    let times = daily::to_openehr(&encode(
        RHYTHM,
        &TimingRepeat {
            time_of_day: repeat.time_of_day.clone(),
            ..TimingRepeat::default()
        },
    )?)?;
    let how_often = TimingRepeat {
        frequency: repeat.frequency.clone(),
        frequency_max: repeat.frequency_max.clone(),
        period: repeat.period.clone(),
        period_max: repeat.period_max.clone(),
        period_unit: repeat.period_unit.clone(),
        ..TimingRepeat::default()
    };
    if how_often == TimingRepeat::default() {
        return Ok(times);
    }
    if let Some(every) = interval(&how_often) {
        return Ok(times.with(EVERY, datum(DV_DURATION, &every)));
    }
    // NOTE: no specification governs this: our own design, a refusal of the daily function
    // says that its archetype has no place for the rhythm, and the words then hold it.
    let daily = in_a_day(&how_often)
        .then(|| encode(RHYTHM, &how_often).and_then(|element| daily::to_openehr(&element)));
    let Some(Ok(held)) = daily else {
        words.push(often(&how_often));
        return Ok(times);
    };
    Ok(times.ports().fold(held, |ports, (port, data)| {
        ports.with_each(port, data.to_vec())
    }))
}

/// Whether `repeat` states a rhythm within one day: a period of seconds,
/// minutes or hours, or of one day.
fn in_a_day(repeat: &TimingRepeat) -> bool {
    match unit_of(repeat.period_unit.as_ref()) {
        Some(TimeUnit::Second | TimeUnit::Minute | TimeUnit::Hour) => true,
        Some(TimeUnit::Day) => amount(repeat.period.as_ref()) == Some("1"),
        _ => false,
    }
}

/// Returns the interval of a `repeat` that occurs once per period of more
/// than one day, a week, a month or a year, `None` for any other rhythm.
fn interval(repeat: &TimingRepeat) -> Option<DvDuration> {
    let once = repeat
        .frequency
        .as_ref()
        .is_none_or(|frequency| frequency.value == Some(1));
    if !once || repeat.frequency_max.is_some() || repeat.period_max.is_some() || in_a_day(repeat) {
        return None;
    }
    let unit = unit_of(repeat.period_unit.as_ref())?;
    // NOTE: a period the archetype cannot hold, such as half a week, is said in words.
    duration::to_iso(RHYTHM, amount(repeat.period.as_ref())?, unit).ok()
}

/// Returns how long one dose takes, adding to `words` a range or an amount
/// the archetype cannot hold.
fn takes(repeat: &TimingRepeat, words: &mut Vec<String>) -> Option<DvDuration> {
    let value = amount(repeat.duration.as_ref())?;
    let unit = unit_of(repeat.duration_unit.as_ref());
    let most = amount(repeat.duration_max.as_ref());
    if most.is_none()
        && let Some(held) = unit.and_then(|unit| duration::to_iso(RHYTHM, value, unit).ok())
    {
        return Some(held);
    }
    words.push(format!(
        "over {} {}",
        range(value, most),
        code_of(repeat.duration_unit.as_ref()).unwrap_or_default()
    ));
    None
}

/// Returns in words each member of `repeat` no node of the archetypes takes.
fn unplaced(repeat: &TimingRepeat) -> Vec<String> {
    let mut words = Vec::new();
    match repeat.bounds {
        Some(TimingRepeatBounds::Duration(ref held)) => {
            if let Some(value) = amount(held.value.as_ref()) {
                let unit = code_of(held.code.as_ref()).unwrap_or_default();
                words.push(format!("for {value} {unit}"));
            }
        }
        Some(TimingRepeatBounds::Range(ref held)) => {
            let side = |side: Option<&fhir_types::r4::quantity::Quantity>| {
                side.and_then(|side| {
                    let value = amount(side.value.as_ref())?;
                    Some(format!(
                        "{value} {}",
                        code_of(side.code.as_ref()).unwrap_or_default()
                    ))
                })
            };
            words.extend(side(held.low.as_ref()).map(|low| format!("for at least {low}")));
            words.extend(side(held.high.as_ref()).map(|high| format!("for at most {high}")));
        }
        Some(TimingRepeatBounds::Period(ref held)) => {
            let at = |at: Option<&primitives::DateTime>| at.and_then(|at| at.value.clone());
            words.extend(at(held.start.as_ref()).map(|start| format!("from {start}")));
            words.extend(at(held.end.as_ref()).map(|end| format!("until {end}")));
        }
        None => {}
    }
    let count = |held: Option<&PositiveInt>| held.and_then(|held| held.value);
    if let Some(times) = count(repeat.count.as_ref()) {
        words.push(format!(
            "{} times in all",
            range(
                &times.to_string(),
                count(repeat.count_max.as_ref())
                    .map(|most| most.to_string())
                    .as_deref()
            )
        ));
    }
    let codes = |held: &[Code]| {
        held.iter()
            .filter_map(|code| code.value.as_deref())
            .collect::<Vec<_>>()
            .join(", ")
    };
    if !repeat.day_of_week.is_empty() {
        words.push(format!("on {}", codes(&repeat.day_of_week)));
    }
    if !repeat.when.is_empty() {
        // NOTE: R4 Timing.repeat.offset is "the number of minutes from the event", and the code
        // of `when` says before or after.
        let offset = repeat
            .offset
            .as_ref()
            .and_then(|offset| offset.value)
            .map_or_default(|minutes| format!(" ({minutes} min)"));
        words.push(format!("when {}{offset}", codes(&repeat.when)));
    }
    words
}

/// Reads the timing at the ports of [`RHYTHM`] back as a `Timing`.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when a port holds a value of another class
/// than it admits, and the refusals of [`daily::to_fhir`] for a time of day.
pub fn to_fhir(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let mut words: Vec<String> = Vec::new();
    if let Some(said) = port_value::<DvTextData>(RHYTHM, ports, WORDS)? {
        words.push(said.value);
    }
    let times = Ports::new().with_each("items[at0004]", ports.all("items[at0004]").to_vec());
    let mut repeat: TimingRepeat = match daily::to_fhir(&times)? {
        Some(element) => decode(RHYTHM, "Timing.repeat", &element)?,
        None => TimingRepeat::default(),
    };
    let mut in_day = Ports::new();
    for port in ["items[at0003]", "items[at0014]"] {
        in_day = in_day.with_each(port, ports.all(port).to_vec());
    }
    let every = port_value::<DvDuration>(RHYTHM, ports, EVERY)?;
    let spaced = every.as_ref().and_then(spacing);
    // NOTE: no specification governs this: our own design, a refusal of the daily function
    // says that a Timing.repeat has no place for the pattern, and the words then hold it.
    let daily: Option<TimingRepeat> = match daily::to_fhir(&in_day) {
        Ok(None) => None,
        Ok(Some(element)) => Some(decode(RHYTHM, "Timing.repeat", &element)?),
        Err(_) => {
            words.push(held_in(&in_day));
            None
        }
    };
    let rhythm = match (daily, spaced) {
        // One dose on the day itself adds nothing to every so many days.
        (Some(day), Some(spaced)) if once_a_day(&day) => Some(spaced),
        (Some(day), Some(spaced)) => {
            words.push(format!("{}, {}", often(&day), often(&spaced)));
            None
        }
        (Some(day), None) => {
            words.extend(every.as_ref().map(|every| format!("every {}", every.value)));
            Some(day)
        }
        (None, spaced) => {
            if spaced.is_none() {
                words.extend(every.as_ref().map(|every| format!("every {}", every.value)));
            }
            spaced
        }
    };
    if let Some(rhythm) = rhythm {
        repeat = TimingRepeat {
            time_of_day: repeat.time_of_day,
            ..rhythm
        };
    }
    finished(repeat, port_value(RHYTHM, ports, TAKES)?, words)
}

/// Reads the timing at the ports of [`RHYTHM_OF_DOSAGE`] back as a `Timing`.
///
/// # Errors
///
/// Returns [`MappingCodeError`] when a port holds no `DV_DURATION`.
pub fn dosage_to_fhir(ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
    let every = port_value::<DvDuration>(RHYTHM_OF_DOSAGE, ports, DOSAGE_EVERY)?;
    let spaced = every.as_ref().and_then(spacing);
    let words = match (&every, &spaced) {
        (Some(every), None) => vec![format!("every {}", every.value)],
        _ => Vec::new(),
    };
    finished(
        spaced.unwrap_or_default(),
        port_value(RHYTHM_OF_DOSAGE, ports, DOSAGE_TAKES)?,
        words,
    )
}

/// Writes nothing: a `Timing` goes in through [`RHYTHM`] alone.
///
/// # Errors
///
/// Never: the function has no refusal.
pub fn dosage_to_openehr(_element: &Value) -> Result<Ports, MappingCodeError> {
    Ok(Ports::new())
}

/// Returns the `Timing` of `repeat`, the duration of one dose and `words`,
/// `None` when they say nothing.
fn finished(
    mut repeat: TimingRepeat,
    takes: Option<DvDuration>,
    mut words: Vec<String>,
) -> Result<Option<Value>, MappingCodeError> {
    if let Some(takes) = takes {
        // NOTE: a duration R4 has no unit for, such as one with a range, is said in words.
        match duration::from_iso(RHYTHM, &takes) {
            Ok((value, unit)) => {
                repeat.duration = Some(Decimal::from(value));
                repeat.duration_unit = Some(Code::from(unit.ucum()));
            }
            Err(_) => words.push(format!("over {}", takes.value)),
        }
    }
    let timing = Timing {
        repeat: (repeat != TimingRepeat::default()).then_some(repeat),
        code: (!words.is_empty()).then(|| CodeableConcept {
            text: Some(primitives::String::from(words.join(AND))),
            ..CodeableConcept::default()
        }),
        ..Timing::default()
    };
    if timing == Timing::default() {
        return Ok(None);
    }
    encode(RHYTHM, &timing).map(Some)
}

/// Returns the `Timing.repeat` of one dose every `every`, `None` when R4 has
/// no unit for it.
fn spacing(every: &DvDuration) -> Option<TimingRepeat> {
    // NOTE: the answer of a refusal is that no Timing.repeat says it, and the caller says it
    // in words.
    let (period, unit) = duration::from_iso(RHYTHM, every).ok()?;
    Some(TimingRepeat {
        frequency: Some(PositiveInt::from(1)),
        period: Some(Decimal::from(period)),
        period_unit: Some(Code::from(unit.ucum())),
        ..TimingRepeat::default()
    })
}

/// Whether `repeat` is one dose a day.
fn once_a_day(repeat: &TimingRepeat) -> bool {
    repeat.frequency.as_ref().and_then(|held| held.value) == Some(1)
        && repeat.frequency_max.is_none()
        && amount(repeat.period.as_ref()) == Some("1")
        && unit_of(repeat.period_unit.as_ref()) == Some(TimeUnit::Day)
}

/// Says how often `repeat` occurs: `3 times per 2 d`, `1 to 2 times per 1 d`.
fn often(repeat: &TimingRepeat) -> String {
    let count = |held: Option<&PositiveInt>| {
        held.and_then(|held| held.value)
            .map(|value| value.to_string())
    };
    let times = range(
        &count(repeat.frequency.as_ref()).unwrap_or_else(|| String::from("1")),
        count(repeat.frequency_max.as_ref()).as_deref(),
    );
    let Some(period) = amount(repeat.period.as_ref()) else {
        return format!("{times} times");
    };
    format!(
        "{times} times per {} {}",
        range(period, amount(repeat.period_max.as_ref())),
        code_of(repeat.period_unit.as_ref()).unwrap_or_default()
    )
}

/// Says in the record's own values the pattern of a day no `Timing.repeat`
/// holds.
fn held_in(ports: &Ports) -> String {
    ports
        .iter()
        .map(|(_, datum)| written(datum))
        .collect::<Vec<_>>()
        .join(AND)
}

/// Says one held value: `every PT6H`, `3 1/d`, `3 1/d to 4 1/d`.
fn written(datum: &Datum) -> String {
    let text = |path: &str| {
        datum.value().pointer(path).map_or_default(|held| {
            held.as_str()
                .map_or_else(|| held.to_string(), str::to_owned)
        })
    };
    let quantity = |at: &str| {
        format!(
            "{} {}",
            text(&format!("{at}/magnitude")),
            text(&format!("{at}/units"))
        )
    };
    match datum.class() {
        DV_DURATION => format!("every {}", text("/value")),
        "DV_QUANTITY" => quantity(""),
        _ => format!("{} to {}", quantity("/lower"), quantity("/upper")),
    }
}

/// Returns `lower`, or `lower to upper` when there is an upper bound.
fn range(lower: &str, upper: Option<&str>) -> String {
    upper.map_or_else(|| lower.to_owned(), |upper| format!("{lower} to {upper}"))
}

/// Returns the text of `code`, or else the display or the code of each of its
/// codings.
fn named(code: &CodeableConcept) -> Vec<String> {
    if let Some(text) = code.text.as_ref().and_then(|text| text.value.clone()) {
        return vec![text];
    }
    code.coding
        .iter()
        .filter_map(|coding| {
            let display = coding.display.as_ref().and_then(|held| held.value.clone());
            display.or_else(|| coding.code.as_ref()?.value.clone())
        })
        .collect()
}

/// Returns the plain text of a decimal.
fn amount(held: Option<&Decimal>) -> Option<&str> {
    held?.value.as_deref()
}

/// Returns the text of a code.
fn code_of(held: Option<&Code>) -> Option<&str> {
    held?.value.as_deref()
}

/// Returns the unit of time a code names.
fn unit_of(held: Option<&Code>) -> Option<TimeUnit> {
    TimeUnit::from_ucum(code_of(held)?)
}
