// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! When a message says each of its results was measured.
//!
//! A sender writes one moment to the second in one field and to the minute or
//! the day in another. Two times are the same when they agree to the coarser
//! precision of the two, and the finer one is the time. A coarse time that
//! several finer ones agree with, such as the day of a curve, is none of them, and
//! one without its minute never takes the hour of another result.
//! No specification governs how two precisions compare: our own design.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Message, Segment};
use jiff::Timestamp;

use crate::hl7v2::blocks::Blocks;
use crate::hl7v2::layout::Layout;
use crate::hl7v2::times;

/// How many precisions a time has that states its minute: the year, the month,
/// the day, the hour and the minute.
const TO_THE_MINUTE: usize = 5;

/// Where a message states a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    /// The order: OBR-7, and OBR-8 when it has an end.
    Order,
    /// The OBX at this place among those of the message, from one: OBX-14.
    Result(usize),
    /// The one specimen of the order: SPM-17.
    Specimen,
}

/// A time a message states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stated {
    /// Where it stands.
    pub(super) source: Source,
    /// The moment, or the start of a period, at each precision it has, the
    /// coarsest first.
    pub(super) from: Vec<String>,
    /// The end of a period, in the same way; empty for a moment.
    pub(super) to: Vec<String>,
    /// The first moment it can have ended: the moment itself, or the end of a period.
    pub(super) ended: Option<Timestamp>,
}

impl Stated {
    /// Returns the time `from` to `to` that stands at `source`, `None` when it
    /// says no moment.
    fn of(
        source: Source,
        (from, to): (Option<&str>, Option<&str>),
        zones: &Zones<'_>,
    ) -> Option<Self> {
        let levels = |text: Option<&str>| text.map_or_default(|text| times::levels(text, zones));
        let (text, from) = (from, levels(from));
        (!from.is_empty()).then(|| Self {
            source,
            from,
            to: levels(to),
            ended: to.or(text).and_then(|end| times::earliest(end, zones)),
        })
    }

    /// Whether this is a moment that agrees with `other`: the same moment, or
    /// an end of the period, since a result of a timed collection is of the
    /// whole of it.
    fn agrees(&self, other: &Self) -> bool {
        self.to.is_empty() && (agree(&self.from, &other.from) || agree(&self.from, &other.to))
    }
}

/// Whether two moments agree to the coarser precision of the two.
fn agree(one: &[String], other: &[String]) -> bool {
    let shared = one.len().min(other.len());
    let at = |moment: &[String]| moment.get(shared.checked_sub(1)?).cloned();
    shared > 0 && at(one) == at(other)
}

/// The results of one order and what may say when they were measured.
#[derive(Default)]
struct Order<'a> {
    /// The OBR.
    request: Option<&'a Segment>,
    /// Each OBX with its place among those of the message, from one.
    results: Vec<(usize, &'a Segment)>,
    /// Each SPM, or the one the order stands below.
    specimens: Vec<&'a Segment>,
}

/// Returns the time the OBR `request` states: OBR-7, and OBR-8 when it has an end.
pub(super) fn ordered(request: &Segment, zones: &Zones<'_>) -> Option<Stated> {
    let times = (request.text(7), request.text(8));
    Stated::of(Source::Order, times, zones)
}

/// Returns when each OBX of `message` was measured, in message order, whatever stands in one
/// event with it.
fn of_each(message: &Message, zones: &Zones<'_>) -> Vec<Option<Stated>> {
    let mut orders: Vec<Order<'_>> = vec![Order::default()];
    let layout = Layout::of(message);
    let mut specimen: Option<&Segment> = None;
    let mut sequence = 0_usize;
    for segment in message.segments() {
        if layout.opens(segment) {
            orders.push(Order::default());
        }
        let Some(order) = orders.last_mut() else {
            continue;
        };
        match segment.id() {
            "OBR" => {
                order.request = Some(segment);
                order.specimens.extend(specimen);
            }
            "OBX" => {
                sequence = sequence.saturating_add(1);
                order.results.push((sequence, segment));
            }
            "SPM" => {
                order.specimens.push(segment);
                specimen = layout.specimen_leads.then_some(segment);
            }
            _ => {}
        }
    }
    orders
        .iter()
        .flat_map(|order| order.stated(zones))
        .collect()
}

/// Returns when each OBX of `message` was measured, in message order, `None`
/// for one nobody states a time of.
pub(super) fn stated(message: &Message, zones: &Zones<'_>) -> Vec<Option<Stated>> {
    let mut times = of_each(message, zones);
    // The results of one block are one event of the record, at the time of its first result.
    for (place, first) in Blocks::of(message).firsts() {
        let time = first.checked_sub(1).and_then(|at| times.get(at).cloned());
        let own = place.checked_sub(1).and_then(|at| times.get_mut(at));
        if let (Some(time), Some(own)) = (time, own) {
            *own = time;
        }
    }
    times
}

/// Returns the own time (OBX-14) of each OBX of `message` by its place, from one, that is not
/// the time of the event it is stored in.
pub(super) fn unstored(message: &Message, zones: &Zones<'_>) -> BTreeMap<usize, Stated> {
    let times = of_each(message, zones);
    let at = |place: usize| times.get(place.checked_sub(1)?)?.as_ref();
    let is_unstored = |(place, first): &(usize, usize)| {
        let own = at(*place).filter(|own| matches!(own.source, Source::Result(_)));
        own.is_some_and(|own| at(*first).is_none_or(|time| !(own.agrees(time) || time.agrees(own))))
    };
    let firsts = Blocks::of(message).firsts().into_iter();
    firsts
        .filter(is_unstored)
        .filter_map(|(place, _)| Some((place, at(place)?.clone())))
        .collect()
}

impl Order<'_> {
    /// Returns when each result of this order was measured.
    fn stated(&self, zones: &Zones<'_>) -> Vec<Option<Stated>> {
        let shared = self.shared(zones);
        let own: Vec<Option<Stated>> = self
            .results
            .iter()
            .map(|(place, result)| {
                Stated::of(Source::Result(*place), (result.text(14), None), zones)
            })
            .collect();
        let all: Vec<&Stated> = shared.iter().chain(own.iter().flatten()).collect();
        own.iter()
            .map(|own| own.as_ref().or(shared.as_ref()))
            .map(|time| time.map(|time| settled(time, &all).clone()))
            .collect()
    }

    /// Returns the time that holds for every result: the order's, or else that
    /// of its one specimen.
    fn shared(&self, zones: &Zones<'_>) -> Option<Stated> {
        let ordered = self.request.and_then(|request| ordered(request, zones));
        ordered.or_else(|| {
            let [specimen] = self.specimens.as_slice() else {
                return None;
            };
            let range = specimen.field(17)?.repetitions().first()?;
            let part = |position| range.component(position)?.subcomponent(1);
            Stated::of(Source::Specimen, (part(1), part(2)), zones)
        })
    }
}

/// Returns the one of `all` that `time` is: the finest it agrees with, or
/// itself when several that do not agree with each other are finer.
///
/// The finer time of the order or its specimen holds for every result. That of
/// another result is this one only when this one states its minute.
fn settled<'a>(time: &'a Stated, all: &[&'a Stated]) -> &'a Stated {
    let same: Vec<&Stated> = all
        .iter()
        .copied()
        .filter(|other| time.agrees(other) && other.from.len() >= time.from.len())
        .filter(|other| {
            other.from.len() == time.from.len()
                || !matches!(other.source, Source::Result(_))
                || time.from.len() >= TO_THE_MINUTE
        })
        .collect();
    let precision = same.iter().map(|other| other.from.len()).max();
    let finest = same
        .iter()
        .copied()
        .find(|other| Some(other.from.len()) == precision);
    match finest {
        Some(finest)
            if same
                .iter()
                .all(|other| *other == finest || other.agrees(finest) || finest.agrees(other)) =>
        {
            finest
        }
        _ => same
            .into_iter()
            .find(|other| other.from.len() == time.from.len())
            .unwrap_or(time),
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::zone::Zones;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{Source, stated, unstored};

    /// The hour of OBX-14 that counts for each of `lines`, results of one order: a test, a
    /// sub-ID, a type, a value and an hour; with the places of those that are not stored.
    fn hours(lines: &[[&str; 5]]) -> (Vec<String>, Vec<usize>) {
        let mut text = String::from(
            "MSH|^~\\&|LAB|NORTHLAB|||20260925150000+0000||ORU^R01|1|P|2.5.1\rOBR|1||F-1|A^Panel^L|||20260925\r",
        );
        for [test, id, kind, value, hour] in lines {
            text.extend([
                "OBX|1|",
                kind,
                "|",
                test,
                "^Synthetic^LN|",
                id,
                "|",
                value,
                "||||||F|||20260925",
                hour,
                "00+0000\r",
            ]);
        }
        let message = lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let zones = Zones::of(&message, None);
        let times = stated(&message, &zones).into_iter().flatten();
        let at = |place: usize| lines.get(place - 1).map_or("", |line| line[4]).to_owned();
        let hours = times.filter_map(|time| match time.source {
            Source::Result(place) => Some(at(place)),
            _ => None,
        });
        let hours = hours.collect();
        (hours, unstored(&message, &zones).into_keys().collect())
    }

    #[test]
    fn late_antibiotics_of_one_order_have_one_time() {
        for ids in [["1", "1"], ["1", "2"]] {
            let [one, other] = ids;
            let late = [
                ["185-9", one, "ST", "S", "09"],
                ["6932-8", other, "ST", "R", "10"],
            ];
            assert_eq!(
                (vec![String::from("09"); 2], vec![2]),
                hours(&late),
                "{ids:?}"
            );
        }
    }

    // The record can hold the second one in a report of its own day, where a message with both
    // has to find it again.
    #[test]
    fn organisms_of_two_times_each_keep_their_own() {
        let both = [
            ["600-7", "1", "ST", "A", "09"],
            ["185-9", "1", "ST", "S", "09"],
            ["600-7", "2", "ST", "B", "10"],
            ["185-9", "2", "ST", "R", "11"],
        ];
        let each = ["09", "09", "10", "10"].map(String::from).to_vec();
        assert_eq!((each, vec![4]), hours(&both));
    }

    #[test]
    fn a_curve_and_a_flat_culture_keep_the_time_of_each_result() {
        let each = (vec![String::from("09"), String::from("10")], Vec::new());
        let curve = [
            ["GLU", "1", "NM", "5.4", "09"],
            ["GLU", "2", "NM", "7.8", "10"],
        ];
        assert_eq!(each, hours(&curve));
        let flat = [
            ["600-7", "", "ST", "A", "09"],
            ["185-9", "", "ST", "S", "10"],
        ];
        assert_eq!(each, hours(&flat));
    }

    // The ORC of a report by specimen stands between the OBR and its results, and the specimen
    // before the orders made of it.
    #[test]
    fn a_report_by_specimen_has_the_times_of_its_own_order_and_specimen() {
        let message = [
            "MSH|^~\\&|LAB|NORTHLAB|||20260925150000+0000||OUL^R22^OUL_R22|1|P|2.5.1",
            "SPM|1|S-1|||||||||||||||20260925080000+0000",
            "OBR|1||F-1|A^Panel^L|||20260925090000+0000",
            "ORC|RE||F-1",
            "OBX|1|NM|1111-1^One^LN||1|mmol/L|||||F",
            "OBR|2||F-2|B^Panel^L",
            "ORC|RE||F-2",
            "OBX|1|NM|2222-2^Two^LN||2|mmol/L|||||F",
            "SPM|2|S-2",
            "OBR|3||F-3|C^Panel^L",
            "ORC|RE||F-3",
            "OBX|1|NM|3333-3^Three^LN||3|mmol/L|||||F",
        ]
        .join("\r")
            + "\r";
        let message = lex(&message, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let sources: Vec<Option<Source>> = stated(&message, &Zones::of(&message, None))
            .iter()
            .map(|time| time.as_ref().map(|time| time.source))
            .collect();
        assert_eq!(
            vec![Some(Source::Order), Some(Source::Specimen), None],
            sources
        );
    }
}
