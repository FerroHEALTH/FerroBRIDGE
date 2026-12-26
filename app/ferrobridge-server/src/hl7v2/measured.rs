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

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Message, Segment};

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
        let from = levels(from);
        (!from.is_empty()).then(|| Self {
            source,
            from,
            to: levels(to),
        })
    }

    /// Whether this is a moment that agrees with `other`: the same moment, or
    /// an end of the period, since a result of a timed collection is of the
    /// whole of it.
    fn agrees(&self, other: &Self) -> bool {
        self.to.is_empty() && (agree(&self.from, &other.from) || agree(&self.from, &other.to))
    }
}

/// Whether `result`, an OBX, states the minute it was measured at itself.
pub(super) fn states_its_minute(result: &Segment, zones: &Zones<'_>) -> bool {
    result
        .text(14)
        .is_some_and(|text| times::levels(text, zones).len() >= TO_THE_MINUTE)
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
    /// Each SPM.
    specimens: Vec<&'a Segment>,
}

/// Returns when each OBX of `message` was measured, in message order, `None`
/// for one nobody states a time of.
pub(super) fn stated(message: &Message, zones: &Zones<'_>) -> Vec<Option<Stated>> {
    let mut orders: Vec<Order<'_>> = vec![Order::default()];
    let mut sequence = 0_usize;
    for segment in message.segments() {
        // NOTE: HL7 v2.5.1 §9.5.2 has the parts of a document after its header (TXA), and they are no
        // results of the order the document is about.
        if matches!(segment.id(), "ORC" | "OBR" | "TXA") {
            orders.push(Order::default());
        }
        let Some(order) = orders.last_mut() else {
            continue;
        };
        match segment.id() {
            "OBR" => order.request = Some(segment),
            "OBX" => {
                sequence = sequence.saturating_add(1);
                order.results.push((sequence, segment));
            }
            "SPM" => order.specimens.push(segment),
            _ => {}
        }
    }
    orders
        .iter()
        .flat_map(|order| order.stated(zones))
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
        let ordered = self.request.and_then(|request| {
            let times = (request.text(7), request.text(8));
            Stated::of(Source::Order, times, zones)
        });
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
