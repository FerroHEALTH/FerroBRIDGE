// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! When a medicine is taken: the `Timing` of a dosage.
//!
//! R4 says of `Timing.code` that it is "a complete statement of whatever is
//! specified in the structured timing data, and either the code or the data
//! may be used to interpret the Timing, with the exception that .repeat.bounds
//! still applies over the code"
//! (<https://hl7.org/fhir/R4/datatypes-definitions.html#Timing.code>). A
//! reader may therefore take either half alone, so a rhythm is either whole
//! in the structure or whole in words, never a structure beside words that
//! change it. The record follows the same rule: a rhythm of which one part
//! has no place stands whole in the timing description (`at0027`).

use fhir_types::r4::codeable_concept::CodeableConcept;
use fhir_types::r4::period::Period;
use fhir_types::r4::primitives;
use fhir_types::r4::primitives::Code;
use fhir_types::r4::primitives::DateTime;
use fhir_types::r4::primitives::Decimal;
use fhir_types::r4::primitives::PositiveInt;
use fhir_types::r4::range::Range;
use fhir_types::r4::timing::Timing;
use fhir_types::r4::timing::TimingRepeat;
use fhir_types::r4::timing::TimingRepeatBounds;
use openehr_its::json::from_canonical_value;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_duration::DvDuration;
use serde_json::Value;
use serde_json::json;

use crate::engine::lens::Lens;
use crate::engine::lens::date_time::DateTimeLens;
use crate::engine::lens::quantity::UCUM;
use crate::engine::library::daily;
use crate::engine::library::datum;
use crate::engine::library::decode;
use crate::engine::library::directions::COUNT;
use crate::engine::library::directions::DAILY;
use crate::engine::library::directions::DAILY_FREQUENCY;
use crate::engine::library::directions::DAILY_INTERVAL;
use crate::engine::library::directions::DAILY_TIMES;
use crate::engine::library::directions::DAILY_WORDS;
use crate::engine::library::directions::DIRECTIONS;
use crate::engine::library::directions::HOLDS;
use crate::engine::library::directions::REPETITION;
use crate::engine::library::directions::REPETITION_DAYS;
use crate::engine::library::directions::REPETITION_FREQUENCY;
use crate::engine::library::directions::REPETITION_INTERVAL;
use crate::engine::library::directions::STARTS;
use crate::engine::library::directions::STOPS;
use crate::engine::library::directions::TAKES;
use crate::engine::library::directions::text_datum;
use crate::engine::library::directions::words;
use crate::engine::library::directions::words::amount;
use crate::engine::library::directions::words::code_of;
use crate::engine::library::duration;
use crate::engine::library::duration::TimeUnit;
use crate::engine::library::encode;
use crate::engine::library::ucum_quantity;
use crate::engine::traverse::functions::Datum;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;

/// The class of a duration.
const DV_DURATION: &str = "DV_DURATION";

/// The ports of the daily function and where each stands from the dosage.
const DAILY_PORTS: [(&str, &str); 3] = [
    ("items[at0003]", DAILY_FREQUENCY),
    ("items[at0014]", DAILY_INTERVAL),
    ("items[at0004]", DAILY_TIMES),
];

/// Writes a `Timing` in its places, or whole in words when a part of it has
/// none. A text or a code beside a rhythm that has its places goes to
/// `beside`.
pub(super) fn to_openehr(
    timing: &Timing,
    beside: &mut Vec<String>,
) -> Result<Ports, MappingCodeError> {
    let mut rest = timing.repeat.clone().unwrap_or_default();
    let mut said: Vec<String> = timing
        .code
        .iter()
        .map(words::concept)
        .filter(|code| !code.is_empty())
        .collect();
    said.extend(timing.event.iter().filter_map(|event| {
        let at = event.value.as_ref()?;
        Some(format!("at {at}"))
    }));
    let (bounded, unbounded) = match rest.bounds.take() {
        Some(ref bounds) => bounds_in(bounds)?,
        None => (Ports::new(), None),
    };
    let rhythm = rest != TimingRepeat::default();
    if rhythm
        && timing.event.is_empty()
        && unbounded.is_none()
        && let Some(placed) = placed(&rest)?
    {
        beside.extend(said.into_iter().map(|code| format!("timing: {code}")));
        return Ok(joined(placed, &bounded));
    }
    said.extend(words::repeat(&rest));
    said.extend(unbounded);
    if said.is_empty() {
        return Ok(bounded);
    }
    Ok(bounded.with(DAILY_WORDS, text_datum(said.join(words::AND))))
}

/// Returns `ports` with every value of `more`.
fn joined(ports: Ports, more: &Ports) -> Ports {
    more.ports().fold(ports, |ports, (port, data)| {
        ports.with_each(port, data.to_vec())
    })
}

/// Returns the ports a rhythm fills, `None` when a part of it has no place.
fn placed(repeat: &TimingRepeat) -> Result<Option<Ports>, MappingCodeError> {
    if !repeat.when.is_empty()
        || repeat.offset.is_some()
        || repeat.period_max.is_some()
        || repeat.count_max.is_some()
        || repeat.duration_max.is_some()
    {
        return Ok(None);
    }
    let Some(mut ports) = how_often(repeat)? else {
        return Ok(None);
    };
    let mut days = Vec::with_capacity(repeat.day_of_week.len());
    for code in words::codes(&repeat.day_of_week) {
        let Some(&(_, node, name)) = words::DAYS.iter().find(|(held, _, _)| *held == code) else {
            return Ok(None);
        };
        days.push(day_in(node, name));
    }
    ports = ports.with_each(REPETITION_DAYS, days);
    if let Some(value) = amount(repeat.duration.as_ref()) {
        let Some(takes) = administration(value, repeat.duration_unit.as_ref()) else {
            return Ok(None);
        };
        ports = ports.with(TAKES, datum(DV_DURATION, &takes));
    }
    if let Some(times) = repeat.count.as_ref().and_then(|count| count.value) {
        ports = ports.with(
            COUNT,
            Datum::new(
                "DV_COUNT",
                json!({ "_type": "DV_COUNT", "magnitude": times }),
            ),
        );
    }
    Ok(Some(ports))
}

/// Returns the ports of how often a medicine is taken and at which times,
/// `None` for a rhythm no archetype holds.
fn how_often(repeat: &TimingRepeat) -> Result<Option<Ports>, MappingCodeError> {
    let mut within = TimingRepeat {
        time_of_day: repeat.time_of_day.clone(),
        ..TimingRepeat::default()
    };
    let mut ports = Ports::new();
    let stated =
        repeat.frequency.is_some() || repeat.frequency_max.is_some() || repeat.period.is_some();
    if stated {
        let (Some(period), Some(unit)) = (
            amount(repeat.period.as_ref()),
            unit_of(repeat.period_unit.as_ref()),
        ) else {
            return Ok(None);
        };
        // A number that is only said to be unknown is no number, so the words hold it.
        let unknown = |held: Option<&PositiveInt>| held.is_some_and(|held| held.value.is_none());
        if unknown(repeat.frequency.as_ref()) || unknown(repeat.frequency_max.as_ref()) {
            return Ok(None);
        }
        let times = repeat.frequency.as_ref().and_then(|held| held.value);
        let once = times.is_none_or(|times| times == 1) && repeat.frequency_max.is_none();
        match unit {
            TimeUnit::Second | TimeUnit::Minute | TimeUnit::Hour => {
                if !within_a_day(period, unit) {
                    return Ok(None);
                }
                within = daily_part(repeat, within);
            }
            TimeUnit::Day if period == "1" => within = daily_part(repeat, within),
            _ if once => {
                // NOTE: the answer of a refusal is that the archetype holds no such interval.
                let Ok(every) = duration::to_iso(DIRECTIONS, period, unit) else {
                    return Ok(None);
                };
                if period == "0" {
                    return Ok(None);
                }
                ports = ports.with(REPETITION_INTERVAL, datum(DV_DURATION, &every));
            }
            TimeUnit::Week | TimeUnit::Month | TimeUnit::Year if period == "1" => {
                let most = repeat.frequency_max.as_ref().and_then(|held| held.value);
                ports = ports.with(
                    REPETITION_FREQUENCY,
                    activities(times.unwrap_or(1), most, unit),
                );
            }
            _ => return Ok(None),
        }
    }
    // The daily function refuses an empty element, and "once a week" says nothing of a day.
    if within == TimingRepeat::default() {
        return Ok(Some(ports));
    }
    // NOTE: no specification governs this: our own design, a refusal of the daily function
    // says that its archetype has no place for the rhythm, and the words then hold it.
    let Ok(held) = daily::to_openehr(&encode(DIRECTIONS, &within)?) else {
        return Ok(None);
    };
    for (port, at) in DAILY_PORTS {
        ports = ports.with_each(at, held.all(port).to_vec());
    }
    Ok(Some(ports))
}

/// Returns `within` with how often `repeat` occurs.
fn daily_part(repeat: &TimingRepeat, within: TimingRepeat) -> TimingRepeat {
    TimingRepeat {
        frequency: repeat.frequency.clone(),
        frequency_max: repeat.frequency_max.clone(),
        period: repeat.period.clone(),
        period_unit: repeat.period_unit.clone(),
        ..within
    }
}

/// Whether a period in seconds, minutes or hours is one the daily timing
/// holds (`timing_daily.v1` `at0014`, `|PT0S..PT24H|`).
fn within_a_day(period: &str, unit: TimeUnit) -> bool {
    let most = match unit {
        TimeUnit::Second => 86_400.0,
        TimeUnit::Minute => 1_440.0,
        _ => 24.0,
    };
    // NOTE: a period that is no number has no place, and the words then hold it.
    period.parse::<f64>().is_ok_and(|period| period <= most)
}

/// Returns how long one dose takes, `None` when `dosage.v2` `at0102`
/// (`PDTHMS`) does not hold it.
fn administration(value: &str, unit: Option<&Code>) -> Option<DvDuration> {
    let unit = unit_of(unit)?;
    if matches!(unit, TimeUnit::Week | TimeUnit::Month | TimeUnit::Year) {
        return None;
    }
    // NOTE: a refusal says that the archetype holds no such amount, and the words then do.
    duration::to_iso(DIRECTIONS, value, unit).ok()
}

/// Returns the datum of a number of doses per week, month or year.
fn activities(times: u32, most: Option<u32>, unit: TimeUnit) -> Datum {
    let per = |times: u32| {
        json!({
            "_type": "DV_QUANTITY",
            "magnitude": f64::from(times),
            "units": format!("1/{}", unit.ucum()),
            "precision": 0
        })
    };
    match most {
        None => Datum::new("DV_QUANTITY", per(times)),
        Some(most) => Datum::new(
            "DV_INTERVAL<DV_QUANTITY>",
            json!({
                "_type": "DV_INTERVAL",
                "lower": per(times),
                "upper": per(most),
                "lower_included": true,
                "upper_included": true,
                "lower_unbounded": false,
                "upper_unbounded": false
            }),
        ),
    }
}

/// Returns the datum of a day of the week, the archetype's code `node`.
fn day_in(node: &str, name: &str) -> Datum {
    Datum::new(
        "DV_CODED_TEXT",
        json!({
            "_type": "DV_CODED_TEXT",
            "value": name,
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                "code_string": node
            }
        }),
    )
}

/// Returns the ports the bounds of a timing fill, and the words for bounds
/// the direction has no place for.
fn bounds_in(bounds: &TimingRepeatBounds) -> Result<(Ports, Option<String>), MappingCodeError> {
    match bounds {
        TimingRepeatBounds::Duration(held) => {
            let value = amount(held.value.as_ref()).unwrap_or_default();
            let named = held.unit.as_ref().and_then(|unit| unit.value.as_deref());
            let unit = code_of(held.code.as_ref()).or(named).unwrap_or_default();
            let ucum = held
                .system
                .as_ref()
                .and_then(|system| system.value.as_deref())
                .is_none_or(|system| system == UCUM);
            let placed = TimeUnit::from_ucum(unit)
                .filter(|_| held.comparator.is_none() && ucum)
                .and_then(|unit| duration::to_iso(DIRECTIONS, value, unit).ok());
            if let Some(placed) = placed {
                let ports = Ports::new().with(HOLDS, datum(DV_DURATION, &placed));
                return Ok((ports, None));
            }
            let comparator = code_of(held.comparator.as_ref())
                .map_or_default(|comparator| format!("{comparator} "));
            Ok((
                Ports::new(),
                Some(format!("for {comparator}{value} {unit}")),
            ))
        }
        TimingRepeatBounds::Range(held) => Ok((Ports::new(), range_in_words(held))),
        TimingRepeatBounds::Period(held) => {
            let mut ports = Ports::new();
            for (port, at) in [(STARTS, held.start.as_ref()), (STOPS, held.end.as_ref())] {
                if let Some(at) = at {
                    let at = Lens::<DvDateTime, DateTime>::put(&DateTimeLens, at, None)
                        .map_err(|source| crate::engine::library::cell(DIRECTIONS, source))?;
                    ports = ports.with(port, datum("DV_DATE_TIME", &at));
                }
            }
            Ok((ports, None))
        }
    }
}

/// Says a range of bounds: `for 5 d to 7 d`, `for at most 7 d`.
fn range_in_words(held: &Range) -> Option<String> {
    let low = held.low.as_ref().map(super::limits::quantity);
    let high = held.high.as_ref().map(super::limits::quantity);
    match (low, high) {
        (Some(low), Some(high)) => Some(format!("for {low} to {high}")),
        (Some(low), None) => Some(format!("for at least {low}")),
        (None, Some(high)) => Some(format!("for at most {high}")),
        (None, None) => None,
    }
}

/// What the record holds of one timing.
#[derive(Debug, Default)]
struct Held {
    /// The parts a `Timing.repeat` holds, all but how often.
    repeat: TimingRepeat,
    /// Each statement of how often within a day.
    within: Vec<TimingRepeat>,
    /// Each statement of how often over days, weeks, months or years.
    over: Vec<TimingRepeat>,
    /// The words the record gives the whole timing.
    described: Vec<String>,
    /// What a `Timing.repeat` has no place for.
    words: Vec<String>,
}

/// Reads the timing back: in the structure when it holds every part, and
/// whole in `Timing.code.text` when it does not. What is no part of a rhythm
/// goes to `beside`.
pub(super) fn to_fhir(
    ports: &Ports,
    beside: &mut Vec<String>,
) -> Result<Option<Timing>, MappingCodeError> {
    let mut held = Held::default();
    if let Some(cluster) = ports.get(DAILY) {
        for node in nodes(cluster.value()) {
            held.within_a_day(node, beside)?;
        }
    }
    if let Some(cluster) = ports.get(REPETITION) {
        for node in nodes(cluster.value()) {
            held.over_days(node);
        }
    }
    held.around(ports, beside);
    let bounds = held.repeat.bounds.take();
    // One dose on the day itself adds nothing to so many days.
    if !held.over.is_empty() && held.within.iter().all(once_a_day) {
        held.within.clear();
    }
    let mut often = held.within;
    often.append(&mut held.over);
    let whole = held.words.is_empty() && held.described.is_empty() && often.len() <= 1;
    let timing = if whole {
        let rhythm = often.pop().unwrap_or_default();
        let repeat = TimingRepeat {
            bounds,
            frequency: rhythm.frequency,
            frequency_max: rhythm.frequency_max,
            period: rhythm.period,
            period_unit: rhythm.period_unit,
            ..held.repeat
        };
        Timing {
            repeat: (repeat != TimingRepeat::default()).then_some(repeat),
            ..Timing::default()
        }
    } else {
        let mut said = held.described;
        if !often.is_empty() {
            let often: Vec<String> = often.iter().map(words::often).collect();
            said.push(often.join(", "));
        }
        said.extend(words::repeat(&held.repeat));
        said.extend(held.words);
        Timing {
            repeat: bounds.map(|bounds| TimingRepeat {
                bounds: Some(bounds),
                ..TimingRepeat::default()
            }),
            code: Some(CodeableConcept {
                text: Some(primitives::String::from(said.join(words::AND))),
                ..CodeableConcept::default()
            }),
            ..Timing::default()
        }
    };
    Ok((timing != Timing::default()).then_some(timing))
}

impl Held {
    /// Reads one node of the daily timing.
    fn within_a_day(
        &mut self,
        node: &Value,
        beside: &mut Vec<String>,
    ) -> Result<(), MappingCodeError> {
        let value = node.get("value");
        match node_id(node) {
            // `at0024` and `at0025`, that it is for when it is needed, are no part of the rhythm.
            "at0024" | "at0025" => {}
            "at0023" => {
                if value
                    .and_then(|held| held.get("value"))
                    .and_then(Value::as_bool)
                    == Some(true)
                {
                    beside.push(String::from("the exact timing is critical"));
                }
            }
            "at0027" => self.described.push(words::value(value)),
            "at0004" => match daily_repeat("items[at0004]", value)? {
                Some(times) => self.repeat.time_of_day.extend(times.time_of_day),
                None => self.words.push(format!("at {}", words::value(value))),
            },
            "at0003" => match daily_repeat("items[at0003]", value)? {
                Some(often) => self.within.push(often),
                None => self.words.push(words::node(node)),
            },
            "at0014" => match daily_repeat("items[at0014]", value)? {
                Some(often) => self.within.push(often),
                None => self.words.push(format!("every {}", words::value(value))),
            },
            _ => self.words.push(words::node(node)),
        }
        Ok(())
    }

    /// Reads one node of the repetition timing.
    fn over_days(&mut self, node: &Value) {
        let value = node.get("value");
        match node_id(node) {
            "at0002" => match value.and_then(spacing) {
                Some(often) => self.over.push(often),
                None => self.words.push(format!("every {}", words::value(value))),
            },
            "at0022" => match value.and_then(per_period) {
                Some(often) => self.over.push(often),
                None => self.words.push(words::node(node)),
            },
            "at0003" => match value.and_then(day_out) {
                Some(day) => self.repeat.day_of_week.push(Code::from(day)),
                None => self.words.push(format!("on {}", words::value(value))),
            },
            "at0021" => self.described.push(words::value(value)),
            _ => self.words.push(words::node(node)),
        }
    }

    /// Reads what stands on the dosage and on the direction: how long one
    /// dose takes, how many there are, and the bounds.
    fn around(&mut self, ports: &Ports, beside: &mut Vec<String>) {
        if let Some(takes) = ports.get(TAKES).map(Datum::value) {
            match iso_amount(takes) {
                Some((value, unit)) => {
                    self.repeat.duration = Some(Decimal::from(value));
                    self.repeat.duration_unit = Some(Code::from(unit.ucum()));
                }
                None => self
                    .words
                    .push(format!("over {}", words::value(Some(takes)))),
            }
        }
        if let Some(count) = ports.get(COUNT).map(Datum::value) {
            let times = count
                .get("magnitude")
                .and_then(Value::as_u64)
                .and_then(|times| u32::try_from(times).ok())
                .filter(|times| *times > 0);
            match times {
                Some(times) => self.repeat.count = Some(PositiveInt::from(times)),
                None => self
                    .words
                    .push(format!("{} times in all", words::value(Some(count)))),
            }
        }
        let at = |port: &str| {
            let held = ports.get(port)?.value().get("value")?.as_str()?;
            Some(DateTime::from(held.to_owned()))
        };
        let (start, end) = (at(STARTS), at(STOPS));
        if start.is_some() || end.is_some() {
            self.repeat.bounds = Some(TimingRepeatBounds::Period(Box::new(Period {
                start,
                end,
                ..Period::default()
            })));
        }
        let Some(holds) = ports.get(HOLDS).map(Datum::value) else {
            return;
        };
        // NOTE: CKM therapeutic_direction.v1 at0066 holds the codes "Indefinite" and "Indefinite -
        // not to be discontinued", which no R4 bound says and which change no rhythm.
        if holds.get("defining_code").is_some() {
            beside.push(format!("duration: {}", words::value(Some(holds))));
            return;
        }
        match iso_amount(holds).filter(|_| self.repeat.bounds.is_none()) {
            Some((value, unit)) => {
                let held = ucum_quantity(&value, unit.ucum());
                self.repeat.bounds = Some(TimingRepeatBounds::Duration(Box::new(
                    fhir_types::r4::duration::Duration {
                        value: held.value,
                        unit: held.unit,
                        system: held.system,
                        code: held.code,
                        ..fhir_types::r4::duration::Duration::default()
                    },
                )));
            }
            None => self
                .words
                .push(format!("for {}", words::value(Some(holds)))),
        }
    }
}

/// Returns each node of a cluster.
pub(super) fn nodes(cluster: &Value) -> impl Iterator<Item = &Value> {
    cluster
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// Returns the value of the first node `id` of a cluster.
pub(super) fn child<'held>(cluster: &'held Value, id: &str) -> Option<&'held Value> {
    nodes(cluster)
        .find(|node| node_id(node) == id)
        .and_then(|node| node.get("value"))
}

/// Returns the node identifier of a node.
pub(super) fn node_id(node: &Value) -> &str {
    node.get("archetype_node_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// Reads one value of the daily timing through the daily function, `None`
/// when a `Timing.repeat` has no place for it.
fn daily_repeat(
    port: &str,
    value: Option<&Value>,
) -> Result<Option<TimingRepeat>, MappingCodeError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let class = value.get("_type").and_then(Value::as_str);
    let ports = Ports::new().with(port, Datum::new(class.unwrap_or_default(), value.clone()));
    // NOTE: no specification governs this: our own design, a refusal of the daily function
    // says that a Timing.repeat has no place for the value, and the words then hold it.
    match daily::to_fhir(&ports) {
        Ok(Some(element)) => decode(DIRECTIONS, "Timing.repeat", &element).map(Some),
        Ok(None) | Err(_) => Ok(None),
    }
}

/// Reads a duration as an amount of one unit of time, `None` for a value of
/// another class or in no such unit.
fn iso_amount(value: &Value) -> Option<(String, TimeUnit)> {
    // NOTE: the answer of a refusal is that R4 has no place for the value, so the caller says it.
    let held: DvDuration = from_canonical_value(value).ok()?;
    duration::from_iso(DIRECTIONS, &held).ok()
}

/// Returns the `Timing.repeat` of one dose every so long.
fn spacing(value: &Value) -> Option<TimingRepeat> {
    let (period, unit) = iso_amount(value)?;
    Some(TimingRepeat {
        frequency: Some(PositiveInt::from(1)),
        period: Some(Decimal::from(period)),
        period_unit: Some(Code::from(unit.ucum())),
        ..TimingRepeat::default()
    })
}

/// Returns the `Timing.repeat` of a number of doses per week, month or year,
/// `None` when the bounds of a range do not both stand in one unit.
fn per_period(value: &Value) -> Option<TimingRepeat> {
    let (times, most, unit) = match (value.get("lower"), value.get("upper")) {
        (None, None) => {
            let (times, unit) = times_per(value)?;
            (times, None, unit)
        }
        (Some(lower), Some(upper)) => {
            let included = |member: &str| value.get(member).and_then(Value::as_bool) != Some(false);
            let (times, unit) = times_per(lower)?;
            let (most, same) = times_per(upper)?;
            if unit != same || !included("lower_included") || !included("upper_included") {
                return None;
            }
            (times, Some(most), unit)
        }
        _ => return None,
    };
    Some(TimingRepeat {
        frequency: Some(PositiveInt::from(times)),
        frequency_max: most.map(PositiveInt::from),
        period: Some(Decimal::from("1")),
        period_unit: Some(Code::from(unit.ucum())),
        ..TimingRepeat::default()
    })
}

/// Returns the whole number and the unit of time of `<n> 1/<unit>`.
fn times_per(quantity: &Value) -> Option<(u32, TimeUnit)> {
    let unit = quantity
        .get("units")
        .and_then(Value::as_str)?
        .strip_prefix("1/")
        .and_then(TimeUnit::from_ucum)?;
    let times = words::value(quantity.get("magnitude").map(|_| quantity));
    let times: u32 = times.split(' ').next()?.parse().ok()?;
    (times > 0).then_some((times, unit))
}

/// Returns the R4 code of a day the archetype names by its own code.
fn day_out(value: &Value) -> Option<&'static str> {
    let local = value
        .pointer("/defining_code/terminology_id/value")
        .and_then(Value::as_str)
        == Some("local");
    let code = value
        .pointer("/defining_code/code_string")
        .and_then(Value::as_str)
        .filter(|_| local)?;
    words::DAYS
        .iter()
        .find(|(_, node, _)| *node == code)
        .map(|(day, _, _)| *day)
}

/// Whether `repeat` is one dose a day.
fn once_a_day(repeat: &TimingRepeat) -> bool {
    repeat.frequency.as_ref().and_then(|held| held.value) == Some(1)
        && repeat.frequency_max.is_none()
        && amount(repeat.period.as_ref()) == Some("1")
        && unit_of(repeat.period_unit.as_ref()) == Some(TimeUnit::Day)
}

/// Returns the unit of time a code names.
fn unit_of(held: Option<&Code>) -> Option<TimeUnit> {
    TimeUnit::from_ucum(code_of(held)?)
}

#[cfg(test)]
mod tests {
    use super::how_often;
    use fhir_types::r4::primitives::{Code, Decimal, PositiveInt};
    use fhir_types::r4::timing::TimingRepeat;

    #[test]
    fn a_weekly_frequency_that_is_only_said_to_be_unknown_is_no_number() {
        let weekly = |frequency: PositiveInt| TimingRepeat {
            frequency: Some(frequency),
            period: Some(Decimal::from("1")),
            period_unit: Some(Code::from("wk")),
            ..TimingRepeat::default()
        };
        let unknown = PositiveInt {
            value: None,
            ..PositiveInt::from(1)
        };
        let held = how_often(&weekly(unknown)).expect("the repeat reads");
        assert!(held.is_none(), "the words hold it");
        let once = how_often(&weekly(PositiveInt::from(1))).expect("the repeat reads");
        assert!(once.is_some(), "once a week is an interval");
    }
}
