// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the patient a kept message names is the one the index holds by the
//! number now.
//!
//! The number was nobody's when the message came, so it can be given to
//! another person since. The name, the birth date and the sex of both have to
//! be there and be equal, the name without its case and its spacing. Anything
//! else is for a person: the bridge weighs no likeness. No specification
//! governs it: our own design.

use fhir_types::codec::Value;
use fhir_types::r4::patient::Patient;
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pixm::identifier::SourceIdentifier;

use crate::hl7v2::Face;
use crate::hl7v2::answer::Settled;
use crate::hl7v2::answer::waits::Waits;
use crate::hl7v2::exchange::Ready;

/// The name of the patient (PID-5).
const PID_5: usize = 5;

/// Their birth date (PID-7).
const PID_7: usize = 7;

/// Their sex (PID-8).
const PID_8: usize = 8;

/// The sex that states none (HL7 table 0001 `U`, FHIR `unknown`).
const NOT_KNOWN: &str = "unknown";

impl Face {
    /// Returns once the patient of a message that is `ready` is the one the index
    /// holds by `number`.
    ///
    /// # Errors
    ///
    /// Returns [`Waits::Unlike`] with the fields that differ or that one of the
    /// two leaves out, and [`Waits::Uncompared`] when the index does not answer.
    pub(in crate::hl7v2) async fn same_person(
        &self,
        ready: &Ready,
        number: &SourceIdentifier,
    ) -> Result<(), Settled> {
        let all = || Settled::Waits(Waits::Unlike(vec![PID_5, PID_7, PID_8]));
        let identity = ready.settings.subject.identity();
        // An index that is no Patient Demographics Supplier states nothing to compare with.
        if !identity.asks_about_merges() {
            return Err(all());
        }
        let known = match identity.demographics(number, &OnBehalfOf::System).await {
            Ok(known) => known,
            Err(error) if error.transient() => {
                tracing::warn!(reason = %crate::indicators::reason(&error), "the patient of a kept message could not be compared");
                return Err(Settled::Waits(Waits::Uncompared));
            }
            Err(_) => return Err(all()),
        };
        let unlike = super::patient_of(&ready.bundle)
            .map_or_else(|| vec![PID_5, PID_7, PID_8], |sent| unlike(sent, &known));
        if unlike.is_empty() {
            Ok(())
        } else {
            Err(Settled::Waits(Waits::Unlike(unlike)))
        }
    }
}

/// Returns the PID fields in which `sent`, the Patient of the message, and
/// `known` differ, or which one of them leaves out.
fn unlike(sent: &Value, known: &Patient) -> Vec<usize> {
    let text = |of: &Value, member: &str| of.get(member).and_then(Value::as_str).map(str::to_owned);
    let names = sent
        .get("name")
        .and_then(Value::as_array)
        .unwrap_or_default();
    let is_named = names.iter().any(|name| {
        let given = name
            .get("given")
            .and_then(Value::as_array)
            .unwrap_or_default();
        let said = written(
            name.get("family").and_then(Value::as_str),
            given.iter().filter_map(Value::as_str),
        );
        said.is_some()
            && known.name.iter().any(|name| {
                let family = name
                    .family
                    .as_ref()
                    .and_then(|family| family.value.as_deref());
                let given = name.given.iter().filter_map(|given| given.value.as_deref());
                written(family, given) == said
            })
    });
    let birth = text(sent, "birthDate");
    let born = known
        .birth_date
        .as_ref()
        .and_then(|date| date.value.as_ref());
    let is_born = birth.is_some() && birth == born.map(ToString::to_string);
    let sex = text(sent, "gender").filter(|sex| sex != NOT_KNOWN);
    let stated = known.gender.as_ref().and_then(|code| code.value.as_ref());
    let is_sexed = sex.is_some() && sex == stated.map(ToString::to_string);
    [(PID_5, is_named), (PID_7, is_born), (PID_8, is_sexed)]
        .into_iter()
        .filter(|(_, same)| !same)
        .map(|(field, _)| field)
        .collect()
}

/// Returns a name as two are compared: the family name and the given names,
/// without their case and their spacing; `None` when one of the two is missing.
fn written<'a>(
    family: Option<&str>,
    given: impl Iterator<Item = &'a str>,
) -> Option<(String, String)> {
    let plain = |text: &str| {
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let family = plain(family?);
    let given = plain(&given.collect::<Vec<_>>().join(" "));
    (!family.is_empty() && !given.is_empty()).then_some((family, given))
}
