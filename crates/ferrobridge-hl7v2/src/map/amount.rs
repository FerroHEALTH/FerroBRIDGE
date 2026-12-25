// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What the amount of an administration (RXA-6) says when it is no amount.

/// The number that stands in RXA-6 for an amount that is not known.
// NOTE: CDC HL7 2.5.1 immunization guide, addendum of 2013-09-20: RXA-6 is 999 when the amount is
// not known or meaningful, and RXA-7 is asked for only when it is not 999. HL7 is silent, so what
// a receiver does with it is our own design.
const NOT_KNOWN: &str = "999";

/// Returns whether `amount`, a number as RXA-6 writes it, says that the amount
/// is not known (`999`, also as `999.0`).
#[must_use]
pub fn is_not_known(amount: &str) -> bool {
    let whole = match amount.split_once('.') {
        Some((whole, rest)) if rest.bytes().all(|digit| digit == b'0') => whole,
        _ => amount,
    };
    whole == NOT_KNOWN
}

#[cfg(test)]
mod tests {
    use super::is_not_known;

    #[test]
    fn only_the_number_999_says_that_an_amount_is_not_known() {
        for (amount, wanted) in [
            ("999", true),
            ("999.0", true),
            ("999.", true),
            ("0.5", false),
            ("999.5", false),
            ("1999", false),
            ("", false),
        ] {
            assert_eq!(wanted, is_not_known(amount), "{amount}");
        }
    }
}
