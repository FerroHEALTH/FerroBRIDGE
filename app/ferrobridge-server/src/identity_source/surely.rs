// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a registration is beyond doubt of the patient who has its number, while a person is
//! asked about somebody else under that number.
//!
//! What is applied then can be a death, and another person can be wrongly under the number at that
//! very moment. So this asks for more than [`super::holder`] does: what is not stated, or is stated
//! of many, is a doubt. No specification governs it: our own design.

use fhir_types::r4::patient::{Patient, PatientMultipleBirth};
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pdqm::matches::MatchedPatient;
use ihe_iti::pixm::identifier::SourceIdentifier;

use super::IdentitySource;
use super::demographics::DemographicsError;
use super::holder::Stated;

/// How a birth date ends that is written for one nobody knows, and that many people share.
const DAY_OF_MANY: &str = "-01-01";

/// What is stated of a child who was born with others.
#[derive(PartialEq, Eq)]
enum Among {
    /// Nothing says that there were others.
    Alone,
    /// There were others, and it is not said which one this is.
    Several,
    /// The place in the order of birth.
    Place(i32),
}

/// All that is compared of a patient.
struct Whole {
    /// The given names, the birth date and the sex.
    stated: Stated,
    /// The family names, folded.
    family: Vec<String>,
    /// Which child of several they are.
    among: Among,
}

impl Stated {
    /// The given names in the order they are written, each once.
    fn names(&self) -> Vec<&str> {
        let mut names = Vec::new();
        for name in &self.given {
            if !names.contains(&name.as_str()) {
                names.push(name);
            }
        }
        names
    }

    /// Whether `next`, a message that came later, says all that this says of who the patient is: the
    /// same, or, when this leaves out the given name or the birth date, no less and nothing else. Then
    /// it says too little to be known as another one.
    #[must_use]
    pub fn is_said_by(&self, next: &Self) -> bool {
        self.is_stated_as(next)
            || !self.tells() && next.says_no_less_than(self) && next.can_be(self)
    }

    /// Whether this states the same as `other`: the given names in one order, the birth date and the
    /// sex, or leaves out the same.
    ///
    /// Two children born together can share a name, or have the same names in another order, so
    /// less than all of it can be the other one.
    fn is_stated_as(&self, other: &Self) -> bool {
        self.names() == other.names() && self.birth == other.birth && self.sex == other.sex
    }

    /// Whether this can be of the person of `other`: nothing that both state differs, whatever the
    /// order of the names and however many there are.
    #[must_use]
    pub fn can_be(&self, other: &Self) -> bool {
        let is_other_sex =
            matches!((&self.sex, &other.sex), (Some(one), Some(other)) if one != other);
        self.is_named_as(other) != Some(false)
            && self.is_born_as(other) != Some(false)
            && !is_other_sex
    }

    /// Whether the given names of the one of this and `other` that states fewer stand in the other one
    /// in the same order, a letter by itself for the name it begins.
    pub(super) fn is_in_order_of(&self, other: &Self) -> bool {
        let (this, other) = (self.names(), other.names());
        let (few, all) = if this.len() <= other.len() {
            (this, other)
        } else {
            (other, this)
        };
        let begins = |one: &str, other: &str| one.chars().count() == 1 && other.starts_with(one);
        let mut all = all.into_iter();
        few.into_iter()
            .all(|one| all.any(|other| one == other || begins(one, other) || begins(other, one)))
    }

    /// Whether both state a first given name, and it is the same one, written out.
    ///
    /// Children born together can share a later name or an initial, and the name that is given for
    /// want of one is left out of both.
    pub(super) fn is_first_named_as(&self, other: &Self) -> bool {
        match (self.given.first(), other.given.first()) {
            (Some(one), Some(other)) => one == other && one.chars().count() > 1,
            _ => false,
        }
    }

    /// Whether this says of `asked` what it does not say of `holder`: the given names or the birth
    /// date of the one, where the other one has different ones.
    fn tells_from(&self, asked: &Self, holder: &Self) -> bool {
        let names = self.names();
        let is_named = !names.is_empty() && names == asked.names() && names != holder.names();
        let is_born =
            self.birth.is_some() && self.birth == asked.birth && self.birth != holder.birth;
        is_named || is_born
    }
}

/// Whether `one` and `other` are the same names in any order, and there is one.
fn are_same(one: &[String], other: &[String]) -> bool {
    !one.is_empty()
        && one.iter().all(|name| other.contains(name))
        && other.iter().all(|name| one.contains(name))
}

impl Whole {
    /// Returns what `patient` states.
    fn of(patient: &Patient) -> Self {
        let family = patient.name.iter();
        let family = family.filter_map(|name| name.family.as_ref()?.value.as_deref());
        Self {
            stated: Stated::of_typed(patient),
            family: family.map(fhir_search::string::fold).collect(),
            among: match &patient.multiple_birth {
                Some(PatientMultipleBirth::Integer(place)) => {
                    place.value.map_or(Among::Several, Among::Place)
                }
                Some(PatientMultipleBirth::Boolean(is_one)) if is_one.value != Some(false) => {
                    Among::Several
                }
                Some(PatientMultipleBirth::Boolean(_)) | None => Among::Alone,
            },
        }
    }

    /// Whether this is beyond doubt of `holder`.
    ///
    /// The given names in their order, the family names, the whole birth date and the sex are stated
    /// by both and are the same. A parent and a child of one name have another birth date. Two
    /// children born together who are not named yet differ in the order of birth alone, and two
    /// others can have the same names in another order.
    fn is_of(&self, holder: &Self) -> bool {
        let (this, held) = (&self.stated, &holder.stated);
        let is_known = |birth: &String| birth.len() == 10 && !birth.ends_with(DAY_OF_MANY);
        this.birth.as_ref().is_some_and(is_known)
            && this.birth == held.birth
            && this.sex.is_some()
            && this.sex == held.sex
            && this.given.iter().any(|one| one.chars().count() > 1)
            && this.names() == held.names()
            && are_same(&self.family, &holder.family)
            && self.among != Among::Several
            && self.among == holder.among
    }
}

/// Whether `one` still stands by itself in the patient index.
// NOTE: PIXm 3.1.0 §2:3.104.4.2: the subsumed patient is the one with `active` `false`.
fn is_active(one: &Patient) -> bool {
    let active = one.active.as_ref().and_then(|active| active.value);
    active != Some(false)
}

/// Whether `patient` is beyond doubt the one active patient among `held`, who have or had a number.
fn is_the_one<'a>(patient: &Patient, held: impl Iterator<Item = &'a Patient>) -> bool {
    let mut active = held.filter(|one| is_active(one));
    let holder = active.next().filter(|_| active.next().is_none());
    holder.is_some_and(|holder| Whole::of(patient).is_of(&Whole::of(holder)))
}

impl IdentitySource {
    /// Asks whether `patient` is beyond doubt the one patient who has the `number`, on behalf of
    /// `on_behalf`. Nobody is where the identity source does not say who has a number.
    ///
    /// # Errors
    /// Returns the errors of [`IdentitySource::holder_compared`].
    pub async fn is_surely_the_holder(
        &self,
        number: &SourceIdentifier,
        patient: &Patient,
        on_behalf: &OnBehalfOf,
    ) -> Result<bool, DemographicsError> {
        match self.having(number, on_behalf).await {
            Ok(held) => Ok(is_the_one(
                patient,
                held.iter().map(MatchedPatient::patient),
            )),
            Err(error) if error.is_not_offered() => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Asks whether what is `stated` can be of an active patient who has the `number`, and not of the
    /// one a person is `asked` about, on behalf of `on_behalf`. It is of the one asked about when it
    /// says all that is said of them, or a name or a birth date of theirs that the patient who has the number does
    /// not have. Nobody is where the identity source does not say who has a number.
    ///
    /// # Errors
    /// Returns the errors of [`IdentitySource::holder_compared`].
    pub async fn can_be_the_holder(
        &self,
        number: &SourceIdentifier,
        (stated, asked): (&Stated, &Stated),
        on_behalf: &OnBehalfOf,
    ) -> Result<bool, DemographicsError> {
        if asked.is_said_by(stated) {
            return Ok(false);
        }
        match self.having(number, on_behalf).await {
            Ok(held) => Ok(held
                .iter()
                .map(MatchedPatient::patient)
                .filter(|one| is_active(one))
                .any(|one| !stated.tells_from(asked, &Stated::of_typed(one)))),
            Err(error) if error.is_not_offered() => Ok(false),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::{Json as _, Path, Value};
    use fhir_types::r4::patient::Patient;

    use super::{Stated, is_the_one};
    use crate::identity_source::holder::Stated;

    /// What the patient index states of who has the number.
    const HOLDER: &str = r#""name": [{"family": "Jansen", "given": ["Anna", "Maria"]}],
        "birthDate": "1992-03-04", "gender": "female""#;

    /// A newborn without a name of their own, the first of two.
    const FIRST: &str = r#""name": [{"family": "Jansen", "given": ["Baby"]}],
        "birthDate": "2026-09-25", "gender": "female", "multipleBirthInteger": 1"#;

    /// The patient with the `members`.
    fn patient(members: &str) -> Patient {
        let patient = format!(r#"{{"resourceType": "Patient", {members}}}"#);
        let Ok(Value::Object(patient)) = serde_json::from_str(&patient) else {
            panic!("not an object: {patient}");
        };
        Patient::from_json(&patient, &mut Path::root("Patient")).expect("a legal Patient")
    }

    /// Whether `holder`, with each pair of `changed` put in, is beyond doubt the holder.
    fn is_sure(holder: &str, changed: &[(&str, &str)]) -> bool {
        let mut told = holder.to_owned();
        for (from, to) in changed {
            assert!(told.contains(from), "{from}");
            told = told.replace(from, to);
        }
        is_the_one(&patient(&told), [patient(holder)].iter())
    }

    #[test]
    fn the_same_names_birth_date_and_sex_are_beyond_doubt() {
        assert!(is_sure(HOLDER, &[]));
        assert!(is_sure(
            HOLDER,
            &[(r#""Anna", "Maria""#, r#""anna maria""#)]
        ));
        assert!(is_sure(FIRST, &[]));
    }

    #[test]
    fn what_differs_or_is_left_out_is_a_doubt() {
        for (what, changed) in [
            ("a twin", (r#""Anna", "Maria""#, r#""Bo""#)),
            ("a twin of one name", (r#""Anna", "Maria""#, r#""Maria""#)),
            (
                "a twin of the same names",
                (r#""Anna", "Maria""#, r#""Maria", "Anna""#),
            ),
            ("an initial", (r#""Anna", "Maria""#, r#""A""#)),
            ("a parent of one name", ("1992-03-04", "1962-08-11")),
            ("a year", ("1992-03-04", "1992")),
            ("another sex", ("female", "male")),
            ("no known sex", ("female", "unknown")),
            ("another family", ("Jansen", "de Vries")),
            ("no family", (r#""family": "Jansen", "#, "")),
            ("no given name", (r#", "given": ["Anna", "Maria"]"#, "")),
        ] {
            assert!(!is_sure(HOLDER, &[changed]), "{what}");
        }
    }

    #[test]
    fn a_birth_date_that_many_share_is_a_doubt() {
        let of_many = HOLDER.replace("1992-03-04", "1992-01-01");
        assert!(!is_sure(&of_many, &[]));
        let initial = HOLDER.replace(r#""Anna", "Maria""#, r#""A""#);
        assert!(!is_sure(&initial, &[]), "an initial is of many too");
    }

    #[test]
    fn only_who_says_the_same_says_it_again() {
        let stated = |members: &str| Stated::of_typed(&patient(members));
        let named = |given: &str, born: &str, sex: &str| {
            stated(&format!(
                r#""name": [{{"given": [{given}]}}], "birthDate": "{born}", "gender": "{sex}""#
            ))
        };
        let (day, both) = ("1992-03-04", r#""Bo", "Maria""#);
        let asked = named(both, day, "female");
        assert!(asked.is_said_by(&asked));
        for (what, next) in [
            ("no name shared", named(r#""Anna""#, day, "female")),
            ("a name shared", named(r#""Anna", "Maria""#, day, "female")),
            ("another order", named(r#""Maria", "Bo""#, day, "female")),
            ("a name less", named(r#""Maria""#, day, "female")),
            ("another sex", named(both, day, "male")),
            ("no sex", named(both, day, "unknown")),
            ("another day", named(both, "1992-04-03", "female")),
        ] {
            assert!(!asked.is_said_by(&next), "{what}");
        }
        let unnamed = stated(r#""birthDate": "1992-03-04", "gender": "female""#);
        assert!(unnamed.is_said_by(&asked), "it says too little");
        assert!(!unnamed.is_said_by(&named(both, day, "male")), "another");
        assert!(!asked.is_said_by(&unnamed), "it says less");
    }

    #[test]
    fn an_update_is_of_the_one_asked_about_by_what_the_holder_does_not_have() {
        let named = |given: &str, born: &str| {
            let members = format!(r#""name": [{{"given": ["{given}"]}}], "birthDate": "{born}""#);
            Stated::of_typed(&patient(&members))
        };
        let (holder, asked) = (named("Anna", "1992-03-04"), named("Bo", "1951-07-23"));
        assert!(named("Bo", "1992-03-04").tells_from(&asked, &holder));
        assert!(named("Anna", "1951-07-23").tells_from(&asked, &holder));
        assert!(!holder.tells_from(&asked, &holder), "it is the holder");
        let typo = named("Anna", "1992-04-03");
        assert!(
            !typo.tells_from(&asked, &holder),
            "a typing error of theirs"
        );
        let twin = named("Bo", "1992-03-04");
        assert!(!named("Anna", "1992-04-03").tells_from(&twin, &holder));
        assert!(named("Bo", "1992-04-03").tells_from(&twin, &holder));
    }

    #[test]
    fn of_children_born_together_the_order_tells_them_apart() {
        let order = r#", "multipleBirthInteger": 1"#;
        for other in [
            r#", "multipleBirthInteger": 2"#,
            r#", "multipleBirthBoolean": true"#,
            "",
        ] {
            assert!(!is_sure(FIRST, &[(order, other)]), "{other}");
        }
        let one_of_two = FIRST.replace(order, r#", "multipleBirthBoolean": true"#);
        assert!(!is_sure(&one_of_two, &[]), "which one is not said");
    }

    /// A newborn twin has the same birth date, and can share a later name or an initial.
    #[test]
    fn the_first_given_name_is_the_same_one_written_out() {
        let named = |given: &str| {
            let given = given.replace(' ', r#"", ""#);
            Stated::of_typed(&patient(&format!(r#""name": [{{"given": ["{given}"]}}]"#)))
        };
        let holder = named("Anna Maria");
        for (given, is_same) in [
            ("Anna Maria", true),
            ("Anna", true),
            ("ANNA", true),
            ("Anna M.", true),
            ("Maria", false),
            ("Maria Anna", false),
            ("A.", false),
            ("A.M.", false),
            ("Bo", false),
        ] {
            assert_eq!(is_same, named(given).is_first_named_as(&holder), "{given}");
            assert_eq!(is_same, holder.is_first_named_as(&named(given)), "{given}");
        }
        let initial = named("A.");
        assert!(!initial.is_first_named_as(&initial), "many share one");
        let unnamed = Stated::of_typed(&patient(r#""birthDate": "1992-03-04""#));
        assert!(!unnamed.is_first_named_as(&holder), "no name");
        assert!(
            !unnamed.is_first_named_as(&unnamed),
            "no name on both sides"
        );
    }

    #[test]
    fn one_active_patient_has_to_have_the_number() {
        let (holder, merged) = (
            patient(HOLDER),
            patient(&format!(r#"{HOLDER}, "active": false"#)),
        );
        assert!(is_the_one(&holder, [merged.clone(), holder.clone()].iter()));
        assert!(!is_the_one(&holder, [merged].iter()));
        assert!(!is_the_one(
            &holder,
            [holder.clone(), holder.clone()].iter()
        ));
        assert!(!is_the_one(&holder, std::iter::empty()));
    }
}
