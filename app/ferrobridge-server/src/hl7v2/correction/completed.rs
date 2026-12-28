// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The same number with its unit in one of two messages alone.
//!
//! A unit that comes later completes the number that stands without one, and one that is
//! missing later takes none away: neither is a correction. A number without a unit reads so
//! by a text of the bridge and not of the laboratory ([`crate::hl7v2::units`]), and the unit
//! of a test its source names ([`crate::hl7v2::unitless`]) holds as long as it is named.
// NOTE: HL7 v2.5.1 §2.5.3: an empty field says nothing of what stands. No specification says what
// a receiver does then: our own design.

use super::plan::{Plan, Said, Status};
use crate::identity::result::Stored;

impl Said {
    /// Whether it is the number of `stored`, which stands without a unit of its sender, and
    /// says otherwise which one it has.
    #[must_use]
    pub fn completes(&self, stored: &Stored) -> bool {
        let value = stored.value.as_ref();
        value.is_some_and(|value| self.fills.contains(value))
    }

    /// Whether it is the number of `stored` and leaves the unit out that stands with it.
    #[must_use]
    pub fn leaves_unit_out(&self, stored: &Stored) -> bool {
        let is_one = self.number.is_some() && self.number == stored.number;
        self.is_bare && is_one && self.value != stored.value && !self.completes(stored)
    }
}

/// Returns what `said`, which corrects nothing, does to `stored` when a unit alone tells the
/// two numbers apart. `None` for any other value, and when what a reader judges the value by
/// would change with it. `older` holds when its message was made first.
pub(super) fn by_unit(stored: &Stored, said: &Said, older: bool) -> Option<Plan> {
    if stored.finality != said.status.finality() {
        return None;
    }
    let (stands, comes) = (&stored.mark.read, &said.mark.read);
    if said.leaves_unit_out(stored) && comes.is_subset(stands) {
        let adds = !said.content.is_subset(&stored.content);
        return Some(if adds { Plan::Kept } else { Plan::Same });
    }
    let is_whole = said.status == Status::Final && said.completes(stored);
    (is_whole && stands.is_subset(comes)).then_some(if older {
        Plan::Older
    } else {
        Plan::Replace { corrects: false }
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::zone::Zones;
    use ferrobridge_hl7v2::parse::lex::lex;

    use crate::hl7v2::correction::plan::{Plan, Refusal, Said, decide, verified_gone};
    use crate::hl7v2::correction::read::orders;
    use crate::identity::result::Stored;
    use crate::identity::store::MemoryStore;

    /// What a message of `minute` says with one OBX that has `fields` from its type on.
    fn said(minute: u8, [kind, value, unit, range]: [&str; 4]) -> Said {
        let text = format!(
            "MSH|^~\\&|LAB|NORTHLAB|||2026120409{minute:02}00+0000||ORU^R01|M-1|P|2.5.1\rOBR|1||F-1|PANEL^Panel^L\rOBX|1|{kind}|K^K^L||{value}|{unit}|{range}||||F\r"
        );
        let message = lex(&text, Charset::Ascii).expect("it lexes").message;
        let zones = Zones::of(&message, None);
        let store = MemoryStore::default();
        let mut found = orders(&message, ("LAB", "NORTHLAB"), &store, &zones);
        let unit = found.first_mut().and_then(|order| order.units.pop());
        unit.expect("one result").said
    }

    /// The result `said` left.
    fn stored(said: Said) -> Stored {
        Stored {
            finality: said.status.finality(),
            what: said.what,
            apart: said.apart,
            value: said.value,
            verified: said.verified,
            pending: BTreeMap::new(),
            number: said.number,
            content: said.content,
            mark: said.mark,
            corrected: None,
            at: said.at,
            told: None,
            of_one_device: true,
            nodes: Vec::new(),
        }
    }

    #[test]
    fn a_unit_alone_is_filled_in() {
        for (bare, whole) in [
            (["NM", "5.4", "", ""], ["NM", "5.4", "mmol/L", ""]),
            (["NM", "5.4", "^^UCUM", ""], ["NM", "5.40", "mmol/L", ""]),
            (["NM", "5.4", "", ""], ["NM", "5.4", "mmol/L", "3.5-5.0"]),
            (["SN", "<^0.8", "", ""], ["SN", "<^0.8", "mg/L", ""]),
        ] {
            let stands = stored(said(10, bare));
            let filled = Ok(Plan::Replace { corrects: false });
            assert_eq!(filled, decide(&stands, &said(20, whole)), "{whole:?}");
            assert_eq!(0, verified_gone(&stands, &said(20, whole)).count());
            assert_eq!(Ok(Plan::Older), decide(&stands, &said(5, whole)));
        }
    }

    #[test]
    fn a_unit_that_is_missing_takes_none_away() {
        let stands = stored(said(10, ["NM", "5.4", "mmol/L", "3.5-5.0"]));
        for (range, plan) in [("3.5-5.0", Plan::Same), ("", Plan::Same)] {
            let bare = said(20, ["NM", "5.4", "", range]);
            assert_eq!(Ok(plan), decide(&stands, &bare), "{range}");
        }
    }

    #[test]
    fn anything_else_needs_a_correction() {
        for (first, next) in [
            (["NM", "5.4", "", ""], ["NM", "4.5", "mmol/L", ""]),
            (["NM", "5.4", "mmol/L", ""], ["NM", "4.5", "", ""]),
            (["NM", "5.4", "mmol/L", ""], ["NM", "5.4", "mg/dL", ""]),
            (
                ["NM", "5.4", "", "3.5-5.0"],
                ["NM", "5.4", "mmol/L", "3.5-5.6"],
            ),
            (["NM", "5.4", "mmol/L", ""], ["NM", "5.4", "", "3.5-5.6"]),
        ] {
            let decided = decide(&stored(said(10, first)), &said(20, next));
            assert_eq!(Err(Refusal::AlreadyFinal), decided, "{first:?}, {next:?}");
        }
    }
}
