// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What OBX-11 says of a result, alone and as a part of one.

use crate::identity::result::Finality;

/// What OBX-11 says of a result (HL7 table 0085).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// It is not final: `P`, `R`, `S` and `I`.
    Open,
    /// It "cannot be obtained for this observation": `X`.
    Absent,
    /// It is final: `F` and every other status.
    Final,
    /// It corrects one sent before: `C`, and `A` that amends one.
    Corrects,
    /// A part of it is final, and another is not.
    FinalOpen,
    /// It corrects one sent before, and another part of it is not final.
    CorrectsOpen,
}

impl Status {
    /// Returns what the code `status` of OBX-11 says.
    #[must_use]
    pub fn of(status: Option<&str>) -> Self {
        match status {
            Some("P" | "R" | "S" | "I") => Self::Open,
            Some("X") => Self::Absent,
            Some("C" | "A") => Self::Corrects,
            _ => Self::Final,
        }
    }

    /// Returns what a result with this status is once it is stored.
    #[must_use]
    pub const fn finality(self) -> Finality {
        match self {
            Self::Open => Finality::Open,
            Self::FinalOpen | Self::CorrectsOpen => Finality::Partly,
            Self::Absent => Finality::Absent,
            Self::Final | Self::Corrects => Finality::Final,
        }
    }

    /// Whether a value with this status is verified.
    #[must_use]
    pub const fn is_verified(self) -> bool {
        matches!(self, Self::Final | Self::Corrects)
    }

    /// Whether it corrects one sent before.
    #[must_use]
    pub const fn corrects(self) -> bool {
        matches!(self, Self::Corrects | Self::CorrectsOpen)
    }

    /// Returns the status of one result of which a part has this one and another has `other`.
    ///
    /// A part that is not final keeps the whole open, and one that corrects makes the whole a
    /// correction. A final part beside an open one is remembered, since only another final one
    /// may take its place. No specification governs it: our own design.
    #[must_use]
    pub fn with(self, other: Self) -> Self {
        let both = [self, other];
        let is_open = both.iter().any(|one| one.finality().is_open());
        let is_final = both
            .iter()
            .any(|one| matches!(one, Self::Final | Self::FinalOpen));
        match (both.iter().any(|one| one.corrects()), is_open) {
            (true, true) => Self::CorrectsOpen,
            (true, false) => Self::Corrects,
            (false, true) if is_final => Self::FinalOpen,
            (false, true) => Self::Open,
            (false, false) if both == [Self::Absent, Self::Absent] => Self::Absent,
            (false, false) => Self::Final,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Status;
    use crate::hl7v2::correction::plan::tests::{CORRECTS, REPLACES, said, stored};
    use crate::hl7v2::correction::plan::{Refusal, Said, decide};

    #[test]
    fn a_result_with_an_open_part_is_not_final_and_still_corrects() {
        for statuses in [["C", "R"], ["R", "C"], ["A", "P"], ["I", "C"]] {
            let [first, second] = statuses.map(|status| Status::of(Some(status)));
            let whole = Said {
                status: first.with(second),
                ..said("F", "4.5", 20)
            };
            let stands = stored(&said("F", "5.4", 10));
            assert_eq!(CORRECTS, decide(&stands, &whole), "{statuses:?}");
            assert_eq!(
                REPLACES,
                decide(&stored(&whole), &said("F", "4.6", 30)),
                "{statuses:?}: the final value needs no C"
            );
            let empty = Said {
                status: first.with(second),
                ..said("F", "", 20)
            };
            assert_eq!(
                Err(Refusal::ValueLeftOut),
                decide(&stands, &empty),
                "{statuses:?}: another value is announced and not sent"
            );
        }
        let of = |status| Status::of(Some(status));
        for (first, second, whole) in [("C", "F", "C"), ("X", "X", "X"), ("X", "F", "F")] {
            assert_eq!(of(whole), of(first).with(of(second)), "{first} {second}");
            assert_eq!(of(whole), of(second).with(of(first)), "{second} {first}");
        }
    }
}
