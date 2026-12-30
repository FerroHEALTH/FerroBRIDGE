// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a message is about the patient who has the number it names.
//!
//! A source can give a number to somebody else, and the pseudonym then still leads to the
//! record of the first. So the identity source is asked who has the number (ITI-78), and
//! that is compared with what the message says of its patient. Nothing of the answer is
//! kept. No specification governs the comparison: our own design.

use std::sync::OnceLock;

use fhir_types::codec::Value;
use fhir_types::r4::patient::Patient;
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pixm::identifier::SourceIdentifier;
use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Meter};

use super::IdentitySource;
use super::demographics::DemographicsError;

/// The messages and events whose patient differs from the patient index, by what differs: it
/// names no patient, no number and no sender.
static COUNTED: OnceLock<Counter<u64>> = OnceLock::new();

/// Counts on `meter`, from now on, the patients who differ from the patient index. A second
/// meter of the process is left out.
pub fn count_on(meter: &Meter) {
    COUNTED.get_or_init(|| {
        meter
            .u64_counter("ferrobridge.patient_number.differences")
            .with_description(
                "Messages and patient events whose patient differs from the patient index",
            )
            .build()
    });
}

/// How the patient of a message compares with the holder of the number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compared {
    /// Nothing says that they are two persons.
    Same,
    /// The birth date is the same and no given name is shared.
    OtherName,
    /// A given name is shared and the birth date is another one.
    OtherBirth,
    /// No given name is shared and the birth date is another one.
    Another,
}

/// What is stated of a patient that tells one person from another.
#[derive(Default, PartialEq, Eq)]
pub struct Stated {
    /// The parts of the given names, folded.
    given: Vec<String>,
    /// The birth date, to the precision it is stated with.
    birth: Option<String>,
}

impl std::fmt::Debug for Stated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stated").finish_non_exhaustive()
    }
}

/// Whether a name of the use `named` is one its bearer has: `temp` is given at birth or in an
/// emergency, and `anonymous` hides who it is.
// NOTE: FHIR R4 NameUse (https://hl7.org/fhir/R4/valueset-name-use.html); HL7 table 0200 is
// mapped to it.
fn is_a_name(named: Option<&str>) -> bool {
    !matches!(named, Some("temp" | "anonymous"))
}

impl Stated {
    /// Returns what the FHIR `patient` states.
    #[must_use]
    pub fn of(patient: &Value) -> Self {
        let names = patient.get("name").and_then(Value::as_array);
        let given = names
            .unwrap_or_default()
            .iter()
            .filter(|name| is_a_name(name.get("use").and_then(Value::as_str)))
            .filter_map(|name| name.get("given").and_then(Value::as_array))
            .flatten()
            .filter_map(Value::as_str);
        Self::from_parts(given, patient.get("birthDate").and_then(Value::as_str))
    }

    /// Returns what `patient` states.
    #[must_use]
    pub fn of_typed(patient: &Patient) -> Self {
        let given = patient
            .name
            .iter()
            .filter(|name| {
                let named = name.r#use.as_ref().and_then(|named| named.value.as_ref());
                is_a_name(named.map(ToString::to_string).as_deref())
            })
            .flat_map(|name| &name.given)
            .filter_map(|given| given.value.as_deref());
        let birth = patient.birth_date.as_ref();
        let birth = birth.and_then(|birth| birth.value.as_ref());
        Self::from_parts(given, birth.map(ToString::to_string).as_deref())
    }

    /// Returns the given names `given` and the birth date `birth` as they are compared: each
    /// part of a name by itself, since a source writes two names in one field or in two.
    fn from_parts<'a>(given: impl Iterator<Item = &'a str>, birth: Option<&str>) -> Self {
        Self {
            given: given
                .flat_map(|name| name.split(|c: char| c.is_whitespace() || matches!(c, '.' | '-')))
                .map(fhir_search::string::fold)
                .filter(|name| !name.is_empty())
                .collect(),
            birth: birth.map(str::to_owned),
        }
    }

    /// Whether both a given name and a birth date are stated, without which nobody is
    /// another person.
    #[must_use]
    pub const fn tells(&self) -> bool {
        !self.given.is_empty() && self.birth.is_some()
    }

    /// Whether this states a given name and a birth date wherever `earlier` does, the birth date as
    /// precisely, without which it says nothing of whom the earlier one was about.
    #[must_use]
    pub fn says_no_less_than(&self, earlier: &Self) -> bool {
        let born = |stated: &Self| stated.birth.as_ref().map_or(0, String::len);
        (earlier.given.is_empty() || !self.given.is_empty()) && born(self) >= born(earlier)
    }

    /// Compares this with `held`, what is stated of the holder of the number.
    ///
    /// One of the two alone may be corrected: a newborn is named, and a birth date is
    /// mistyped. An initial is the name it begins, and two birth dates are compared to the
    /// precision both have. A family name and the sex say nothing: a number can pass to a
    /// relative, and a marriage changes a name.
    #[must_use]
    pub fn compared(&self, held: &Self) -> Compared {
        let is_other_birth = match (&self.birth, &held.birth) {
            (Some(born), Some(held)) => {
                !born.starts_with(held.as_str()) && !held.starts_with(born.as_str())
            }
            _ => false,
        };
        let is_shared = self.given.iter().any(|one| {
            held.given
                .iter()
                .any(|other| one.starts_with(other.as_str()) || other.starts_with(one.as_str()))
        });
        let is_other_name = !is_shared && !self.given.is_empty() && !held.given.is_empty();
        match (is_other_name, is_other_birth) {
            (true, true) => Compared::Another,
            (true, false) => Compared::OtherName,
            (false, true) => Compared::OtherBirth,
            (false, false) => Compared::Same,
        }
    }

    /// Compares this with each of `held`, whom the number names or named, and returns what the
    /// nearest of them says: a merged patient is still who they were.
    fn nearest(&self, held: impl Iterator<Item = Self>) -> Compared {
        let mut nearest = None;
        for compared in held.map(|held| self.compared(&held)) {
            if compared == Compared::Same {
                return compared;
            }
            if matches!(nearest, None | Some(Compared::Another)) {
                nearest = Some(compared);
            }
        }
        nearest.unwrap_or(Compared::Same)
    }
}

impl IdentitySource {
    /// Asks who has the `number` and compares them with `stated`, on behalf of `on_behalf`.
    ///
    /// The identity source is not asked when `stated` cannot tell two persons apart. A
    /// number nobody has is nobody else's.
    ///
    /// # Errors
    /// Returns [`DemographicsError::Upstream`] when the exchange failed.
    pub async fn holder_compared(
        &self,
        number: &SourceIdentifier,
        stated: &Stated,
        on_behalf: &OnBehalfOf,
    ) -> Result<Compared, DemographicsError> {
        if !stated.tells() {
            return Ok(Compared::Same);
        }
        self.nearest_holder(number, stated, on_behalf).await
    }

    /// Returns whether who has the `number` can be the person a merge states as `named`, on behalf
    /// of `on_behalf`: nobody has it, or they are not another person. Of a name or a birth date
    /// that is stated alone, nothing may differ.
    ///
    /// # Errors
    /// Returns [`DemographicsError::Upstream`] when the exchange failed.
    pub async fn holder_fits(
        &self,
        number: &SourceIdentifier,
        named: &Stated,
        on_behalf: &OnBehalfOf,
    ) -> Result<bool, DemographicsError> {
        if named.given.is_empty() && named.birth.is_none() {
            return Ok(true);
        }
        let compared = self.nearest_holder(number, named, on_behalf).await?;
        Ok(compared == Compared::Same || named.tells() && compared != Compared::Another)
    }

    /// Asks who has the `number`, compares them with `stated` and counts a difference.
    async fn nearest_holder(
        &self,
        number: &SourceIdentifier,
        stated: &Stated,
        on_behalf: &OnBehalfOf,
    ) -> Result<Compared, DemographicsError> {
        let held = self.matching(number, on_behalf).await?;
        let compared = stated.nearest(held.iter().map(|one| Stated::of_typed(one.patient())));
        if compared != Compared::Same {
            if let Some(counted) = COUNTED.get() {
                counted.add(1, &[KeyValue::new("differs", compared.differs())]);
            }
            tracing::info!(
                name: "patient_number_compared",
                differs = compared.differs(),
                "what is said of a patient differs from the patient index"
            );
        }
        Ok(compared)
    }

    /// Whether the identity source lets this client ask who has the number `named`, which
    /// nothing is stored without.
    ///
    /// # Errors
    /// Returns [`DemographicsError::Upstream`] when it may answer later.
    pub async fn says_who_has(&self, named: &SourceIdentifier) -> Result<bool, DemographicsError> {
        match self.matching(named, &OnBehalfOf::System).await {
            Ok(_) => Ok(true),
            Err(error) if error.transient() => Err(error),
            Err(_refused) => Ok(false),
        }
    }
}

impl Compared {
    /// Returns what differs, as the log names it.
    const fn differs(self) -> &'static str {
        match self {
            Self::Same => "nothing",
            Self::OtherName => "given-name",
            Self::OtherBirth => "birth-date",
            Self::Another => "given-name-and-birth-date",
        }
    }
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::{Compared, Stated};

    /// What `given` and `birth` state.
    fn stated(given: &[&str], birth: &str) -> Stated {
        Stated::from_parts(given.iter().copied(), (!birth.is_empty()).then_some(birth))
    }

    /// Compares the message with the holder.
    fn compared(message: (&[&str], &str), holder: (&[&str], &str)) -> Compared {
        stated(message.0, message.1).compared(&stated(holder.0, holder.1))
    }

    #[test]
    fn another_name_and_another_birth_date_are_another_person() {
        let first = (&["Anna"][..], "1940-01-01");
        assert_eq!(
            Compared::Another,
            compared((&["Bram"], "1985-06-15"), first)
        );
        assert_eq!(
            Compared::Another,
            compared((&["Bram"], "1940-06-15"), first)
        );
    }

    #[test]
    fn a_correction_of_one_of_the_two_is_the_same_person() {
        let first = (&["Anna", "Maria"][..], "1940-01-01");
        assert_eq!(
            Compared::OtherName,
            compared((&["Bram"], "1940-01-01"), first)
        );
        for given in [
            "Anna",
            "M.",
            "ANNA",
            "Maria Anna",
            "Ann\u{e1}",
            "Anna-Sofie",
        ] {
            assert_eq!(
                Compared::OtherBirth,
                compared((&[given], "1940-10-01"), first),
                "{given}"
            );
        }
    }

    #[test]
    fn what_is_not_stated_makes_nobody_another_person() {
        let first = (&["Anna"][..], "1940-01-01");
        assert_eq!(Compared::OtherBirth, compared((&[], "1985-06-15"), first));
        for birth in ["", "1940"] {
            assert_eq!(Compared::OtherName, compared((&["Bram"], birth), first));
        }
        assert_eq!(
            Compared::OtherBirth,
            compared((&["Bram"], "1985-06-15"), (&["."], "1940-01-01"))
        );
    }

    #[test]
    fn what_states_less_says_nothing_of_whom_the_earlier_one_was_about() {
        let earlier = stated(&["Bram"], "1985-06-15");
        for (given, birth, is_full) in [
            (&["Bram"][..], "1985-06-15", true),
            (&["Anna"], "1940-01-01", true),
            (&["Bram"], "", false),
            (&["Bram"], "1985", false),
            (&[], "1985-06-15", false),
        ] {
            let later = stated(given, birth);
            assert_eq!(
                is_full,
                later.says_no_less_than(&earlier),
                "{given:?} {birth}"
            );
            assert!(
                later.says_no_less_than(&stated(&[], "")),
                "nothing was stated"
            );
        }
    }

    #[test]
    fn a_name_given_for_want_of_one_is_no_name() {
        // FHIR R4 NameUse: `temp` is assigned at birth or in an emergency.
        for named in ["temp", "anonymous"] {
            let patient = format!(
                r#"{{"resourceType":"Patient","birthDate":"1900-01-01","name":[{{"use":"{named}","given":["Nomen"]}}]}}"#
            );
            let patient = serde_json::from_str::<Value>(&patient).expect("a legal Patient");
            assert!(!Stated::of(&patient).tells(), "{named}");
        }
    }

    #[test]
    fn a_merged_patient_is_still_who_they_were() {
        let held = || {
            [
                stated(&["Nomen"], "1900-01-01"),
                stated(&["Anna"], "1940-01-01"),
            ]
        };
        let compared = |given, birth| stated(&[given], birth).nearest(held().into_iter());
        assert_eq!(Compared::Same, compared("Nomen", "1900-01-01"));
        assert_eq!(Compared::Same, compared("Anna", "1940-01-01"));
        assert_eq!(Compared::OtherBirth, compared("Anna", "1941-01-01"));
        assert_eq!(Compared::Another, compared("Bram", "1985-06-15"));
        assert_eq!(
            Compared::Same,
            stated(&["Bram"], "1985-06-15").nearest(std::iter::empty())
        );
    }

    #[test]
    fn nothing_of_a_patient_is_in_the_debug_text() {
        assert_eq!(
            "Stated { .. }",
            format!("{:?}", stated(&["Anna"], "1940-01-01"))
        );
    }
}
