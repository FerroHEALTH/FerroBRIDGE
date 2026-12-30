// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a message is about the patient who has the number it names.
//!
//! A source can give a number to somebody else, and the pseudonym then still leads to the
//! record of the first. So the identity source is asked who has the number (ITI-78), and
//! that is compared with what the message says of its patient. Nothing of the answer is
//! kept. No specification governs the comparison: our own design.

use fhir_types::codec::Value;
use fhir_types::r4::patient::Patient;
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pixm::identifier::SourceIdentifier;

use super::IdentitySource;
use super::demographics::DemographicsError;

/// How the patient of a message compares with the holder of the number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compared {
    /// Nothing says that they are two persons.
    Same,
    /// No given name is shared and the birth date is another one.
    Another,
}

/// What is stated of a patient that tells one person from another.
#[derive(Default, PartialEq, Eq)]
pub struct Stated {
    /// The given names, folded, without the point of an initial.
    given: Vec<String>,
    /// The birth date, to the precision it is stated with.
    birth: Option<String>,
}

impl std::fmt::Debug for Stated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stated").finish_non_exhaustive()
    }
}

impl Stated {
    /// Returns what the FHIR `patient` states.
    #[must_use]
    pub fn of(patient: &Value) -> Self {
        let names = patient.get("name").and_then(Value::as_array);
        let given = names
            .unwrap_or_default()
            .iter()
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
            .flat_map(|name| &name.given)
            .filter_map(|given| given.value.as_deref());
        let birth = patient.birth_date.as_ref();
        let birth = birth.and_then(|birth| birth.value.as_ref());
        Self::from_parts(given, birth.map(ToString::to_string).as_deref())
    }

    /// Returns the given names `given` and the birth date `birth` as they are compared.
    fn from_parts<'a>(given: impl Iterator<Item = &'a str>, birth: Option<&str>) -> Self {
        Self {
            given: given
                .map(|name| fhir_search::string::fold(name.trim().trim_end_matches('.')))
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

    /// Compares this with `held`, what is stated of the holder of the number.
    ///
    /// One of the two alone may be corrected: a newborn is named, and a birth date is
    /// mistyped. An initial is the name it begins, and two birth dates are compared to the
    /// precision both have. A family name and the sex say nothing: a number can pass to a
    /// relative, and a marriage changes a name.
    #[must_use]
    pub fn compared(&self, held: &Self) -> Compared {
        let (Some(born), Some(held_born)) = (&self.birth, &held.birth) else {
            return Compared::Same;
        };
        if self.given.is_empty() || held.given.is_empty() {
            return Compared::Same;
        }
        let other_birth =
            !born.starts_with(held_born.as_str()) && !held_born.starts_with(born.as_str());
        let shared = self.given.iter().any(|one| {
            held.given
                .iter()
                .any(|other| one.starts_with(other.as_str()) || other.starts_with(one.as_str()))
        });
        if other_birth && !shared {
            Compared::Another
        } else {
            Compared::Same
        }
    }
}

impl IdentitySource {
    /// Asks who has the `number` and compares them with `stated`, on behalf of `on_behalf`.
    ///
    /// The identity source is not asked when `stated` cannot tell two persons apart. A
    /// number no active patient has is nobody else's.
    ///
    /// # Errors
    /// Returns the errors of [`IdentitySource::demographics`] but the one for no patient.
    pub async fn holder_compared(
        &self,
        number: &SourceIdentifier,
        stated: &Stated,
        on_behalf: &OnBehalfOf,
    ) -> Result<Compared, DemographicsError> {
        if !stated.tells() {
            return Ok(Compared::Same);
        }
        match self.demographics(number, on_behalf).await {
            Ok(holder) => Ok(stated.compared(&Stated::of_typed(&holder))),
            Err(DemographicsError::NotOne { count: 0 }) => Ok(Compared::Same),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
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
        assert_eq!(Compared::Same, compared((&["Anna"], "1940-10-01"), first));
        assert_eq!(Compared::Same, compared((&["Bram"], "1940-01-01"), first));
        assert_eq!(Compared::Same, compared((&["M."], "1985-06-15"), first));
        assert_eq!(Compared::Same, compared((&["ANNA"], "1985-06-15"), first));
    }

    #[test]
    fn what_is_not_stated_makes_nobody_another_person() {
        let first = (&["Anna"][..], "1940-01-01");
        assert_eq!(Compared::Same, compared((&[], "1985-06-15"), first));
        assert_eq!(Compared::Same, compared((&["Bram"], ""), first));
        assert_eq!(Compared::Same, compared((&["Bram"], "1940"), first));
        assert_eq!(
            Compared::Same,
            compared((&["Bram"], "1985-06-15"), (&["."], "1940-01-01"))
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
