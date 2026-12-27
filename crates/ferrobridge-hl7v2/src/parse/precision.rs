// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The degree of precision of a time stamp (TS.2), read into the time itself.
//!
//! Up to v2.5.1 a `TS` has a second component that "is either the same as or
//! overrides the precision indicated by the first component. It may not indicate
//! greater precision" (HL7 v2.5.1 §2.A.77.2): `199904011200^L` is April 1999. The
//! time is cut to it here, so every reader of the message sees no part the sender
//! does not vouch for. What the message wrote stays in [`Field::written`].
//!
//! [`Field::written`]: crate::parse::Field::written

use hl7v2_types::model::SegmentRef;

use crate::parse::structure::version_key;
use crate::parse::{Component, Field, Location, Parsed, Segment, Unplaced};

/// The first version whose times have no degree of precision: its fields are `DTM`.
const WITHOUT: [u32; 2] = [2, 6];

/// Where a field holds its times.
#[derive(Debug, Clone, Copy)]
enum Times {
    /// The field is one time: `TS`.
    One,
    /// Its first two components are a time each: `DR`.
    Range,
}

impl Times {
    /// Returns where a field of the type `code` holds its times, `None` for one that
    /// is no time.
    fn of(code: &str) -> Option<Self> {
        match code {
            // The definitions a message of an earlier version can be read by have `DTM` there.
            "TS" | "DTM" => Some(Self::One),
            "DR" => Some(Self::Range),
            _ => None,
        }
    }
}

/// Cuts each time in the segments of `placed`, each with the node that places it, to
/// the degree of precision it states, in a message whose version has one.
pub(super) fn cut_each(parsed: &mut Parsed, placed: &[(usize, &'static SegmentRef)]) {
    let declared = parsed.message.version().and_then(version_key);
    if declared.is_some_and(|declared| declared.as_slice() < WITHOUT.as_slice()) {
        for (index, node) in placed {
            cut(parsed, *index, node);
        }
    }
}

/// Cuts each time in the segment at `index`, which `node` places, to the degree of
/// precision it states, and counts each degree that is not read.
fn cut(parsed: &mut Parsed, index: usize, node: &'static SegmentRef) {
    let Some(segment) = parsed.message.segments.get(index) else {
        return;
    };
    let stated = stated(segment, node);
    if stated.is_empty() {
        return;
    }
    let location = parsed.location(index);
    let Some(segment) = parsed.message.segments.get_mut(index) else {
        return;
    };
    for (place, times) in stated {
        let Some(field) = segment.fields.get_mut(place) else {
            continue;
        };
        for (repetition, value) in (1_usize..).zip(&mut field.repetitions) {
            let mut at = location.clone().with_field(place.saturating_add(1));
            at.repetition = Some(repetition);
            let unread = match times {
                Times::One => one(&mut value.components, at),
                Times::Range => range(&mut value.components, &at),
            };
            let unread = unread.into_iter();
            parsed
                .unplaced
                .extend(unread.map(|location| Unplaced::UnreadPrecision { location }));
        }
    }
}

/// Returns the index of each field of `segment`, which `node` places, that is a time and
/// can state a degree of precision, with where it holds its times.
///
/// Most fields have one part, so that is asked before their type.
fn stated(segment: &Segment, node: &'static SegmentRef) -> Vec<(usize, Times)> {
    let has_parts = |field: &Field| {
        field.repetitions.iter().any(|one| match &*one.components {
            [] => false,
            [only] => only.subcomponents.len() > 1,
            _ => true,
        })
    };
    let mut found = Vec::new();
    for definition in node.segment.fields {
        let position = usize::from(definition.position);
        let Some(place) = position.checked_sub(1) else {
            continue;
        };
        if !segment.fields.get(place).is_some_and(has_parts) {
            continue;
        }
        // OBX-5 is of the type OBX-2 names.
        let times = if position == 5 && segment.id == "OBX" {
            segment.text(2).and_then(Times::of)
        } else {
            let declared = definition.data_type.as_ref();
            declared.and_then(|declared| Times::of(declared.code()))
        };
        found.extend(times.map(|times| (place, times)));
    }
    found
}

/// Cuts the time in the first of `components` to the degree in the second, and
/// returns the place of a degree that is not read.
fn one(components: &mut [Component], mut at: Location) -> Vec<Location> {
    let [time, degree, ..] = components else {
        return Vec::new();
    };
    let Some(degree) = degree.subcomponent(1) else {
        return Vec::new();
    };
    at.component = Some(2);
    let time = time.subcomponents.first_mut();
    let is_read = time.is_none_or(|time| cut_to(time, degree));
    if is_read { Vec::new() } else { vec![at] }
}

/// Cuts each of the two times of a range to the degree beside it, and returns the
/// place of each degree that is not read.
fn range(components: &mut [Component], at: &Location) -> Vec<Location> {
    let mut unread = Vec::new();
    for (component, value) in (1_usize..).zip(components.iter_mut().take(2)) {
        let [time, degree, ..] = value.subcomponents.as_mut_slice() else {
            continue;
        };
        if crate::parse::valued(degree) && !cut_to(time, degree) {
            let mut at = at.clone();
            at.component = Some(component);
            at.subcomponent = Some(2);
            unread.push(at);
        }
    }
    unread
}

/// Cuts `time` to `degree`, and returns whether the degree is read: it is one of HL7
/// table 0529 and no finer than the time.
///
/// The offset stays, since MSH-7 gives it to the times of the whole message. An empty
/// time has no precision, and one that is no time stays as it is for its reader to
/// refuse.
fn cut_to(time: &mut String, degree: &str) -> bool {
    if !crate::parse::valued(time) {
        return true;
    }
    // NOTE: HL7 v2.5.1, table 0529: year, month, day, hour, minute and second.
    let wanted = match degree {
        "Y" => 4,
        "L" => 6,
        "D" => 8,
        "H" => 10,
        "M" => 12,
        "S" => 14,
        _ => return false,
    };
    let digits = time.bytes().take_while(u8::is_ascii_digit).count();
    let Some((stated, rest)) = time.split_at_checked(digits) else {
        return true;
    };
    let is_time = matches!(digits, 4 | 6 | 8 | 10 | 12 | 14)
        && (rest.is_empty() || rest.starts_with(['.', '+', '-']));
    if !is_time {
        return true;
    }
    let Some(kept) = stated.get(..wanted) else {
        return false;
    };
    let offset = rest.find(['+', '-']).and_then(|start| rest.get(start..));
    *time = format!("{kept}{}", offset.unwrap_or_default());
    true
}

#[cfg(test)]
mod tests {
    use super::cut_to;

    #[test]
    fn a_degree_of_precision_overrides_the_digits_and_never_adds_any() {
        for (time, degree, cut, is_read) in [
            // The example of HL7 v2.5.1 §2.A.77.2.
            ("199904011200", "L", "199904", true),
            ("19500101", "Y", "1950", true),
            ("19500101", "D", "19500101", true),
            ("20260925143015.123+0200", "S", "20260925143015+0200", true),
            ("20260925143015+0200", "M", "202609251430+0200", true),
            ("20260925143015+0200", "H", "2026092514+0200", true),
            ("20260925143015+0200", "D", "20260925+0200", true),
            ("1950", "D", "1950", false),
            ("202609251430+0200", "S", "202609251430+0200", false),
            ("19500101", "y", "19500101", false),
            ("19500101", "X", "19500101", false),
            ("", "D", "", true),
            ("\"\"", "D", "\"\"", true),
            ("this morning", "D", "this morning", true),
            ("2026092513000", "D", "2026092513000", true),
        ] {
            let mut read = String::from(time);
            assert_eq!(is_read, cut_to(&mut read, degree), "{time}^{degree}");
            assert_eq!(cut, read, "{time}^{degree}");
        }
    }
}
