// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a message is about the patient who has the number it names.
//!
//! A source can give a number to somebody else, and the pseudonym then still leads to the
//! record of the first. So the identity source is asked who has the number (ITI-78), and
//! that is compared with what the message says of its patient. Nothing of the answer is
//! kept. That it confirmed the patient is remembered while the pseudonym of the number is
//! ([`super::cache`]). No specification governs the comparison: our own design.

use std::sync::OnceLock;

use fhir_types::codec::Value;
use fhir_types::r4::patient::Patient;
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pdqm::error::PdqmError;
use ihe_iti::pdqm::matches::MatchedPatient;
use ihe_iti::pixm::identifier::SourceIdentifier;
use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Meter};
use secrecy::{ExposeSecret as _, SecretString};

use super::cache::{PseudonymCache, Since};
use super::demographics::DemographicsError;
use super::{IdentitySource, PseudonymError, day};
use crate::identity::store::Asked;

/// The messages and events whose patient differs from the patient index, by what differs: it
/// names no patient, no number and no sender.
static COUNTED: OnceLock<Counter<u64>> = OnceLock::new();

/// The messages and events whose patient was compared with nobody, since the configuration says
/// that the identity source does not offer ITI-78.
static UNCOMPARED: OnceLock<Counter<u64>> = OnceLock::new();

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
    UNCOMPARED.get_or_init(|| {
        meter
            .u64_counter("ferrobridge.patient_number.uncompared")
            .with_description(
                "Messages and patient events whose patient was compared with nobody, since the patient index does not offer ITI-78",
            )
            .build()
    });
}

/// Counts a patient who was compared with nobody.
fn uncompared() {
    if let Some(counted) = UNCOMPARED.get() {
        counted.add(1, &[]);
    }
}

/// What an identity source says when it is asked who has a number.
#[derive(Debug)]
pub enum WhoHas {
    /// It answers.
    Answered,
    /// It does not offer the question (ITI-78).
    NotOffered,
    /// It refuses the question, for another reason than that.
    Refused(DemographicsError),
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
    /// While a registration under the number is open: something that both state is not the same,
    /// or nothing of either tells who it is.
    InDoubt,
    /// The number has two active patients, and nothing says which of them this is and whose the
    /// pseudonym is.
    TwoPatients,
    /// What is said was done before the first day on which the patient has the number, and not all
    /// that is stated of the two is the same.
    BeforeTheirs,
}

/// What a comparison found.
#[derive(Debug)]
pub struct Found {
    /// How the patient compares with the holder of the number.
    pub compared: Compared,
    /// For another person, the number with what is stated of both, by which the same question is
    /// known again. It is for a digest, never to be kept or shown.
    pub people: Option<SecretString>,
    /// Whether neither a given name nor a birth date could be compared, so what a person says of
    /// it holds for the one message alone.
    pub is_blind: bool,
    /// Whether no given name is shared and the birth date is another one, however strictly it was
    /// compared.
    pub is_another: bool,
    /// Whether the number has two active patients and this is not surely both, so that nobody can
    /// say that it is of the one whose pseudonym is used.
    pub is_of_two: bool,
}

impl From<Compared> for Found {
    fn from(compared: Compared) -> Self {
        Self {
            compared,
            people: None,
            is_blind: false,
            is_another: compared == Compared::Another,
            is_of_two: compared == Compared::TwoPatients,
        }
    }
}

/// What is stated of a patient that tells one person from another.
#[derive(Default, PartialEq, Eq)]
pub struct Stated {
    /// The parts of the given names, folded.
    pub(super) given: Vec<String>,
    /// The birth date, to the precision it is stated with.
    pub(super) birth: Option<String>,
    /// The sex, `None` when it is unknown.
    pub(super) sex: Option<String>,
    /// When what is said of them was done.
    done: Vec<String>,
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

/// Whether `c` stands between two parts of a name, as the marks between initials do: it is no
/// letter, no digit and no accent of its own.
// NOTE: no specification governs this: our own design, and the same as FerroPIX has it
// (FerroHEALTH/FerroPIX#1447), so that both read "J/M" as "Johannes".
fn is_between(c: char) -> bool {
    !c.is_alphanumeric() && !matches!(c, '\u{300}'..='\u{36f}')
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
        let birth = patient.get("birthDate").and_then(Value::as_str);
        Self::from_parts(given, birth).of_sex(patient.get("gender").and_then(Value::as_str))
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
        let sex = patient.gender.as_ref();
        let sex = sex.and_then(|sex| sex.value.as_ref());
        Self::from_parts(given, birth.map(ToString::to_string).as_deref())
            .of_sex(sex.map(ToString::to_string).as_deref())
    }

    /// Returns this with the sex `sex`.
    // NOTE: FHIR R4 AdministrativeGender (https://hl7.org/fhir/R4/valueset-administrative-gender.html):
    // `unknown` states none.
    fn of_sex(self, sex: Option<&str>) -> Self {
        Self {
            sex: sex.filter(|sex| *sex != "unknown").map(str::to_owned),
            ..self
        }
    }

    /// Returns this about something that was `done` then, as it is stated.
    #[must_use]
    pub fn done_at(self, done: &[String]) -> Self {
        Self {
            done: done.to_vec(),
            ..self
        }
    }

    /// Returns the given names `given` and the birth date `birth` as they are compared: each
    /// part of a name by itself, since a source writes two names in one field or in two.
    fn from_parts<'a>(given: impl Iterator<Item = &'a str>, birth: Option<&str>) -> Self {
        Self {
            given: given
                .flat_map(|name| name.split(is_between))
                .map(fhir_search::string::fold)
                .filter(|name| !name.is_empty())
                .collect(),
            birth: birth.map(str::to_owned),
            ..Self::default()
        }
    }

    /// Whether both a given name and a birth date are stated, without which nobody is
    /// another person.
    #[must_use]
    pub const fn tells(&self) -> bool {
        !self.given.is_empty() && self.birth.is_some()
    }

    /// Returns this as one text, the same one whatever the order of the names.
    fn written(&self) -> String {
        let mut given: Vec<&str> = self.given.iter().map(String::as_str).collect();
        given.sort_unstable();
        let birth = self.birth.as_deref().unwrap_or_default();
        format!("{birth}\u{1f}{}", given.join("\u{1f}"))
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

    /// Whether the given names are the same as those of `held`, `None` when one of the two states
    /// none. All names of the one are among those of the other, and a letter by itself is the name
    /// it begins.
    pub(super) fn is_named_as(&self, held: &Self) -> Option<bool> {
        let begins = |one: &str, other: &str| one.chars().count() == 1 && other.starts_with(one);
        let is_in = |one: &String, all: &[String]| {
            all.iter()
                .any(|other| one == other || begins(one, other) || begins(other, one))
        };
        let are_in = |few: &[String], all: &[String]| few.iter().all(|one| is_in(one, all));
        let is_stated = !self.given.is_empty() && !held.given.is_empty();
        is_stated.then(|| are_in(&self.given, &held.given) || are_in(&held.given, &self.given))
    }

    /// Whether the birth date is the one of `held` to the precision both have, `None` when one of
    /// the two states none.
    pub(super) fn is_born_as(&self, held: &Self) -> Option<bool> {
        let (born, held) = (self.birth.as_deref()?, held.birth.as_deref()?);
        Some(born.starts_with(held) || held.starts_with(born))
    }

    /// Whether a given name or a birth date can be compared with `held`.
    fn can_be_told_from(&self, held: &Self) -> bool {
        self.is_named_as(held).is_some() || self.is_born_as(held).is_some()
    }

    /// Whether the given names in their order, the birth date and the sex are the same as those of
    /// `held` wherever both state them, and one of the first two is stated by both.
    fn is_the_same_as(&self, held: &Self) -> bool {
        self.can_be_told_from(held) && self.can_be(held) && self.is_in_order_of(held)
    }

    /// Whether this and `other`, two patients under one number, are one patient who stands there
    /// twice: both state a whole birth date and a given name, and neither those nor the sex differ.
    ///
    /// An initial or a birth year is the same for many, so neither makes two people one.
    fn stands_twice_as(&self, other: &Self) -> bool {
        let is_whole = |one: &Self| one.birth.as_ref().is_some_and(|birth| birth.len() == 10);
        let are_in = |few: &Self, all: &Self| {
            few.given.iter().all(|one| all.given.contains(one))
                && few.given.iter().any(|one| one.chars().count() > 1)
        };
        is_whole(self)
            && self.is_the_same_as(other)
            && self.birth == other.birth
            && (are_in(self, other) || are_in(other, self))
    }

    /// Compares this with each of `held`, whom the number names or named, and returns what the
    /// nearest of them says: a merged patient is still who they were.
    fn nearest<'a>(&self, held: impl Iterator<Item = &'a Self>) -> Compared {
        let mut nearest = None;
        for compared in held.map(|held| self.compared(held)) {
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

/// Somebody the identity source names for a number.
struct Named {
    /// The id of the resource they are, empty when it has none.
    id: String,
    /// Whether they are not merged into another.
    is_active: bool,
    /// What it states of them.
    stated: Stated,
    /// The first day on which they have the number, when it states one.
    first_day: Option<String>,
}

impl Named {
    /// Returns what the identity source answered of `patient`, who has or had the `number`.
    // NOTE: PIXm 3.1.0 §2:3.104.4.2: the subsumed patient is the one with `active` `false`.
    fn of(patient: &Patient, number: &SourceIdentifier) -> Self {
        let active = patient.active.as_ref().and_then(|active| active.value);
        Self {
            id: patient.id.clone().unwrap_or_default(),
            is_active: active != Some(false),
            stated: Stated::of_typed(patient),
            first_day: day::first_of(patient, number),
        }
    }
}

/// Compares `stated` with everybody `held` names for one number.
///
/// Of two active patients nothing says whose the pseudonym is, as around the day a number is
/// handed on, so only what is stated of one patient who stands there twice is surely about the right
/// one. A merged patient
/// of whom too little is stated to tell two persons apart vouches for nobody. What was done before
/// the first day of who has the number can be of the one before, so it has to be surely theirs.
fn compared_with(stated: &Stated, held: &[Named]) -> Compared {
    let counts = |one: &&Named| one.is_active || one.stated.tells();
    let nearest = stated.nearest(held.iter().filter(counts).map(|one| &one.stated));
    if nearest == Compared::Another || is_surely_held_by(stated, held) {
        return nearest;
    }
    if are_several(held) {
        return Compared::TwoPatients;
    }
    let first_day = held.iter().find(|one| one.is_active);
    let first_day = first_day.and_then(|one| one.first_day.as_deref());
    match first_day {
        Some(first) if stated.done.iter().any(|one| day::is_before(one, first)) => {
            Compared::BeforeTheirs
        }
        _ => nearest,
    }
}

/// Whether `held` names more than one active patient.
fn are_several(held: &[Named]) -> bool {
    held.iter().filter(|one| one.is_active).count() > 1
}

/// Whether nothing that is `stated` differs from what `held` says of who has the number: from the
/// holder or from a patient merged into them. Several active patients have to be one who stands
/// there several times, since what is not stated can be what tells them apart.
fn is_surely_held_by(stated: &Stated, held: &[Named]) -> bool {
    if are_several(held) {
        let active = held.iter().filter(|one| one.is_active);
        let active: Vec<&Stated> = active.map(|one| &one.stated).collect();
        let is_one = |one: &Stated| active.iter().all(|other| one.stands_twice_as(other));
        return active
            .iter()
            .all(|one| stated.is_the_same_as(one) && is_one(one));
    }
    held.iter()
        .filter(|one| one.is_active || one.stated.tells())
        .any(|one| stated.is_the_same_as(&one.stated))
}

/// Whether what is `stated` is surely of who has the number by what `held` says, and names them by
/// their first given name too. A birth date alone is that of each child born together.
fn is_named_as_held_by(stated: &Stated, held: &[Named]) -> bool {
    let mut named = held
        .iter()
        .filter(|one| one.is_active || one.stated.tells())
        .filter(|one| stated.is_the_same_as(&one.stated));
    is_surely_held_by(stated, held) && named.any(|one| stated.is_first_named_as(&one.stated))
}

/// Returns the `number` with what is `stated` of its patient and of those who are `held` to have
/// it, as one text.
fn people_of((number, stated): (&SourceIdentifier, String), mut held: Vec<String>) -> SecretString {
    held.sort_unstable();
    let number = [number.system(), number.value().expose_secret()].map(str::to_owned);
    let all = number.into_iter().chain([stated]).chain(held);
    SecretString::from(all.collect::<Vec<_>>().join("\u{1e}"))
}

/// Returns everybody `held` names as one text, the same one whatever their order. Two persons of
/// whom nothing is stated are told apart by the id of their resource.
fn everybody(held: &[Named]) -> String {
    let mut all: Vec<String> = held
        .iter()
        .map(|one| {
            let stated = one.stated.written();
            format!("{}\u{1f}{}\u{1f}{stated}", one.id, one.is_active)
        })
        .collect();
    all.sort_unstable();
    all.join("\u{1e}")
}

/// Whom the identity source names for a number.
pub struct Held {
    /// Where the cache stood before it was asked.
    since: Option<Since>,
    /// Everybody it names, `None` when it does not offer the question.
    named: Option<Vec<Named>>,
}

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Held").finish_non_exhaustive()
    }
}

impl IdentitySource {
    /// Asks who has the `number` and compares them with `stated`, on behalf of `on_behalf`.
    ///
    /// The identity source is not asked when `stated` cannot tell two persons apart. A
    /// number nobody has is nobody else's. An identity source that does not offer the question
    /// is compared with nobody when the configuration says so, and fails otherwise.
    ///
    /// # Errors
    /// Returns [`DemographicsError::DomainUnknown`] for a number of a domain the identity source
    /// does not know, and [`DemographicsError::Upstream`] when the exchange failed.
    pub async fn holder_compared(
        &self,
        number: &SourceIdentifier,
        stated: &Stated,
        on_behalf: &OnBehalfOf,
    ) -> Result<Found, DemographicsError> {
        if !stated.tells() {
            return Ok(Compared::Same.into());
        }
        let held = self.held(number, on_behalf).await?;
        Ok(self.judged((number, stated), held).await)
    }

    /// Asks who has the `number`, on behalf of `on_behalf`, for [`IdentitySource::judged`].
    ///
    /// A pseudonym that is kept without its holder is dropped first, so whoever needs it asks for
    /// it beside this question. An identity source that does not offer the question names no
    /// holder, so the pseudonym is then asked for each time.
    ///
    /// # Errors
    /// Returns the errors of [`IdentitySource::holder_compared`].
    pub async fn held(
        &self,
        number: &SourceIdentifier,
        on_behalf: &OnBehalfOf,
    ) -> Result<Held, DemographicsError> {
        if let Some(cache) = &self.cache {
            cache.drop_unnamed(number);
        }
        let since = self.cache.as_ref().map(PseudonymCache::since);
        let named = match self.having(number, on_behalf).await {
            Err(error) if !self.offers_patient_search && error.is_not_offered() => None,
            held => {
                let held = held?;
                let named = held.iter().map(|one| Named::of(one.patient(), number));
                Some(named.collect())
            }
        };
        Ok(Held { since, named })
    }

    /// Whether what the identity source said when it was asked ahead can still be used: it names
    /// somebody, and no pseudonym was forgotten since.
    ///
    /// A number nobody had can have been given out in the meantime.
    #[must_use]
    pub fn stands(&self, held: &Held) -> bool {
        let is_nobodys = held.named.as_ref().is_some_and(Vec::is_empty);
        let changes = held.since.map(|since| since.changes);
        !is_nobodys && changes == self.cache.as_ref().map(PseudonymCache::changes)
    }

    /// Compares what is `stated` of the patient of the `number` with whom the identity source
    /// `held` it to be. One without a given name or a birth date is another person than nobody, but
    /// can be either of two active patients, or the one who had the number before.
    pub async fn judged(
        &self,
        (number, stated): (&SourceIdentifier, &Stated),
        held: Held,
    ) -> Found {
        let since = held.since;
        let Some(held) = held.named else {
            if stated.tells() {
                uncompared();
            }
            return Compared::Same.into();
        };
        let compared = self.nearest_holder((number, stated), &held, since).await;
        let is_held = matches!(compared, Compared::TwoPatients | Compared::BeforeTheirs);
        if !stated.tells() && !is_held {
            return Compared::Same.into();
        }
        if let (Some(cache), Some(since)) = (&self.cache, since)
            && compared == Compared::Same
            && matches!(held.as_slice(), [one] if one.stated.tells())
        {
            cache.confirm(since, number, &stated.written());
        }
        let is_told_apart = matches!(compared, Compared::Another | Compared::BeforeTheirs);
        let people = is_told_apart.then(|| {
            let held = held.iter().map(|one| one.stated.written()).collect();
            people_of((number, stated.written()), held)
        });
        Found {
            compared,
            people,
            is_blind: compared == Compared::BeforeTheirs
                && !held.iter().any(|one| stated.can_be_told_from(&one.stated)),
            is_another: compared == Compared::Another,
            is_of_two: compared != Compared::Same && are_several(&held),
        }
    }

    /// Compares more strictly than [`IdentitySource::judged`]: one difference in the given name, the
    /// birth date or the sex is [`Compared::InDoubt`], and so is a patient of whom neither a name nor
    /// a birth date can be compared. While it is `asked` whose the number is, the identity source may
    /// name the wrong one for it, so a patient is then in doubt as well who is not named by the same
    /// first given name. Two active patients are
    /// [`Compared::TwoPatients`] all the same, and `people` is then `None`: a person who says that
    /// this is one of them does not say whose the pseudonym is.
    ///
    /// A number nobody has is nobody else's.
    pub async fn judged_while_open(
        &self,
        (number, stated): (&SourceIdentifier, &Stated),
        Held { since, named }: Held,
        asked: Option<Asked>,
    ) -> Found {
        let mut compared = Compared::InDoubt;
        let mut is_another = false;
        if let Some(held) = &named {
            // It forgets a pseudonym that is kept of somebody else, for one who is the holder too.
            let nearest = self.nearest_holder((number, stated), held, since).await;
            is_another = nearest == Compared::Another;
            if nearest == Compared::TwoPatients {
                compared = nearest;
            }
            let is_theirs = match asked {
                Some(_) => is_named_as_held_by(stated, held),
                None => is_surely_held_by(stated, held),
            };
            if held.is_empty() || is_theirs {
                return Compared::Same.into();
            }
        } else {
            uncompared();
        }
        let held = named.unwrap_or_default();
        let with_sex = |one: &Stated| {
            let sex = one.sex.as_deref().unwrap_or_default();
            format!("{}\u{1f}{sex}", one.written())
        };
        let all = held.iter().map(|one| with_sex(&one.stated)).collect();
        let is_of_two = are_several(&held);
        // Where nothing differs and too little is said, the next message can be of another person.
        let is_blind = !held.iter().any(|one| stated.can_be_told_from(&one.stated))
            || is_surely_held_by(stated, &held);
        Found {
            compared,
            people: (!is_of_two).then(|| people_of((number, with_sex(stated)), all)),
            is_blind,
            is_another,
            is_of_two,
        }
    }

    /// Compares the person a merge states as `named` with who has the `number`, on behalf of
    /// `on_behalf`: the same when nobody has it, and another one when what is stated alone, a name
    /// or a birth date, differs.
    ///
    /// # Errors
    /// Returns the errors of [`IdentitySource::holder_compared`].
    pub async fn survivor_compared(
        &self,
        number: &SourceIdentifier,
        named: &Stated,
        on_behalf: &OnBehalfOf,
    ) -> Result<Compared, DemographicsError> {
        if named.given.is_empty() && named.birth.is_none() {
            return Ok(Compared::Same);
        }
        let Held { since, named: held } = self.held(number, on_behalf).await?;
        let Some(held) = held else {
            uncompared();
            return Ok(Compared::Same);
        };
        let compared = self.nearest_holder((number, named), &held, since).await;
        Ok(match compared {
            Compared::Same => Compared::Same,
            _ if !named.tells() => Compared::Another,
            compared => compared,
        })
    }

    /// Compares `stated` with everybody `held` names for the `number`, asked at `since`, counts a
    /// difference and forgets a number that is of another person, or whose pseudonym is kept of
    /// another one than it names now.
    async fn nearest_holder(
        &self,
        (number, stated): (&SourceIdentifier, &Stated),
        held: &[Named],
        since: Option<Since>,
    ) -> Compared {
        let compared = compared_with(stated, held);
        let is_kept_of_them = match (&self.cache, since) {
            (Some(cache), Some(since)) => cache.is_of(since, number, &everybody(held)),
            _ => true,
        };
        if compared == Compared::Another || !is_kept_of_them {
            self.forget_number(number).await;
        }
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
        compared
    }

    /// Whether the identity source confirmed before that the patient of whom `stated` is said has
    /// the `number`, and its pseudonym is still kept.
    #[must_use]
    pub fn is_confirmed(&self, number: &SourceIdentifier, stated: &Stated) -> bool {
        let cache = self.cache.as_ref();
        cache.is_some_and(|cache| cache.is_confirmed(number, &stated.written()))
    }

    /// Asks for the pseudonym of the `number` ahead of whoever needs it, when the answer would be
    /// kept and none is, and once more when the holder of the kept one was named once
    /// ([`IdentitySource::ask_again`]). It asks for no new pseudonym.
    pub async fn look_ahead(&self, number: &SourceIdentifier, on_behalf: &OnBehalfOf) {
        let Some(cache) = self.cache.as_ref().filter(|cache| cache.serving()) else {
            return;
        };
        if cache.get(number).is_some() {
            if cache.is_named_once(number) {
                self.ask_again(number, on_behalf).await;
            }
            return;
        }
        // NOTE: no specification governs this: our own design; whoever needs the pseudonym asks
        // again, and is told then.
        if let Err(error) = self.recorded(number, on_behalf).await {
            tracing::debug!(error = %ferrohealth_server::run::chain(&error), "a pseudonym could not be asked ahead");
        }
    }

    /// Asks for the pseudonym of the `number` again when one is kept, for a message that nothing
    /// else shows to be of the same patient.
    ///
    /// The same one stays, with what is noted beside it. Another one is forgotten on every replica,
    /// and after a failure this replica drops it, so whoever needs it asks for it and is told.
    pub async fn ask_again(&self, number: &SourceIdentifier, on_behalf: &OnBehalfOf) {
        let is_kept = |cache: &&PseudonymCache| cache.get(number).is_some();
        let Some(cache) = self.cache.as_ref().filter(is_kept) else {
            return;
        };
        let since = cache.since();
        match self.asked(number, &[], on_behalf).await {
            Ok(Some(person)) if cache.is_same_again(since, number, &person) => {}
            Err(error) if error.transient() => {
                tracing::debug!(error = %ferrohealth_server::run::chain(&error), "a kept pseudonym could not be asked again");
                cache.drop_here(number);
            }
            Ok(_) | Err(_) => self.forget_number(number).await,
        }
    }

    /// Forgets what is kept of the `number`, whose patient may be changed or in doubt, on every
    /// replica.
    pub(super) async fn forget_number(&self, number: &SourceIdentifier) {
        let Some(cache) = &self.cache else {
            return;
        };
        let named = (number.system(), number.value().expose_secret());
        if let Err(error) = cache.forget([named]).await {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a patient number was forgotten on this replica and could not be announced to the others");
        }
    }

    /// Asks for everybody the `number` names or named (ITI-78), and tells an unknown domain from
    /// an identity source that offers no such question.
    // NOTE: PDQm 3.2.0 §2:3.78.4.1.3 Case 4 answers an unknown domain with a 404 and a `not-found`
    // issue, as a server without the resource does; ITI-83 has an answer of its own for the domain.
    pub(super) async fn having(
        &self,
        number: &SourceIdentifier,
        on_behalf: &OnBehalfOf,
    ) -> Result<Vec<MatchedPatient>, DemographicsError> {
        let held = self.matching(number, on_behalf).await;
        if let Err(DemographicsError::Upstream(error)) = &held
            && matches!(**error, PdqmError::DomainNotRecognized)
            && let Err(unknown @ PseudonymError::DomainUnknown { .. }) =
                self.recorded(number, on_behalf).await
        {
            return Err(DemographicsError::DomainUnknown(unknown));
        }
        held
    }

    /// Returns what the identity source says when it is asked who has the number `named`.
    ///
    /// # Errors
    /// Returns [`DemographicsError::Upstream`] when it may answer later.
    pub async fn says_who_has(
        &self,
        named: &SourceIdentifier,
    ) -> Result<WhoHas, DemographicsError> {
        match self.having(named, &OnBehalfOf::System).await {
            Ok(_) => Ok(WhoHas::Answered),
            Err(error) if error.is_not_offered() => Ok(WhoHas::NotOffered),
            Err(error) if error.transient() => Err(error),
            Err(refused) => Ok(WhoHas::Refused(refused)),
        }
    }
}

impl Compared {
    /// Whether a registration that is on its way can settle it: it corrects who has the number, or
    /// ends the number of one of the two.
    #[must_use]
    pub const fn can_be_settled(self) -> bool {
        matches!(self, Self::InDoubt | Self::TwoPatients)
    }

    /// Returns what differs, as the log names it.
    const fn differs(self) -> &'static str {
        match self {
            Self::Same => "nothing",
            Self::OtherName => "given-name",
            Self::OtherBirth => "birth-date",
            Self::Another => "given-name-and-birth-date",
            Self::InDoubt => "in-doubt",
            Self::TwoPatients => "two-patients",
            Self::BeforeTheirs => "before-their-first-day",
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
    fn initials_are_the_names_they_begin_whatever_stands_between_them() {
        let first = (&["Johannes"][..], "1940-01-01");
        for given in ["J.M.", "J/M", "J,M", "J. M.", "J.-M."] {
            assert_eq!(
                Compared::OtherBirth,
                compared((&[given], "1985-06-15"), first),
                "{given}"
            );
        }
        assert_eq!(Compared::Another, compared((&["B/M"], "1985-06-15"), first));
        // An accent that is a character of its own parts no name.
        let line = (&["Line"][..], "1940-01-01");
        assert_eq!(
            Compared::Another,
            compared((&["Ce\u{301}line"], "1985-06-15"), line)
        );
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
    fn while_a_registration_is_open_one_difference_is_enough() {
        let of = |given: &[&str], birth: &str, sex: &str| stated(given, birth).of_sex(Some(sex));
        let holder = of(&["Anna", "Maria"], "1940-01-01", "female");
        for (nth, (given, birth, sex, is_same)) in [
            (&["Anna", "Maria"][..], "1940-01-01", "female", true),
            (&["Maria"], "1940", "unknown", true),
            (&["Maria", "Anna"], "1940-01-01", "female", false),
            (&["M.A."], "1940-01-01", "female", false),
            (&["A.M."], "1940-01-01", "female", true),
            (&["Anna"], "", "female", true),
            (&[], "1940-01-01", "female", true),
            (&["Bram"], "1940-01-01", "female", false),
            (&["Anna", "Sofia"], "1940-01-01", "female", false),
            (&["Ann"], "1940-01-01", "female", false),
            (&["Anna"], "1940-10-01", "female", false),
            (&["Anna"], "1940-01-01", "male", false),
            (&["Bram"], "", "female", false),
            (&[], "1985", "female", false),
            (&[], "", "female", false),
        ]
        .into_iter()
        .enumerate()
        {
            let message = of(given, birth, sex);
            assert_eq!(is_same, message.is_the_same_as(&holder), "row {nth}");
            assert_eq!(
                is_same,
                holder.is_the_same_as(&message),
                "row {nth}, turned"
            );
        }
    }

    /// While it is asked whose the number is: a result of the newborn twin of who has the number
    /// states the birth date alone, a later name, or an initial.
    #[test]
    fn while_a_question_is_open_the_first_given_name_is_the_same_one() {
        let of = |given: &[&str], birth: &str| stated(given, birth).of_sex(Some("female"));
        let holder = || {
            [Named {
                id: String::from("synthetic"),
                is_active: true,
                stated: of(&["Anna", "Maria"], "1940-01-01"),
                first_day: None,
            }]
        };
        for (given, birth, is_held_by, is_named) in [
            (&["Anna", "Maria"][..], "1940-01-01", true, true),
            (&["Anna"], "1940-01-01", true, true),
            (&["ANNA"], "", true, true),
            (&["Anna M."], "1940-01-01", true, true),
            (&[], "1940-01-01", true, false),
            (&["Maria"], "1940-01-01", true, false),
            (&["A."], "1940-01-01", true, false),
            (&["A.M."], "1940-01-01", true, false),
            (&["Anna"], "1940-10-01", false, false),
            (&["Bo"], "1940-01-01", false, false),
            (&[], "", false, false),
        ] {
            let message = of(given, birth);
            let row = format!("{given:?} {birth}");
            assert_eq!(is_held_by, is_surely_held_by(&message, &holder()), "{row}");
            assert_eq!(is_named, is_named_as_held_by(&message, &holder()), "{row}");
        }
    }

    #[test]
    fn what_states_less_says_nothing_of_whom_the_earlier_one_was_about() {
        let earlier = stated(&["Bram"], "1985-06-15");
        let rows = [
            (&["Bram"][..], "1985-06-15", true),
            (&["Anna"], "1940-01-01", true),
            (&["Bram"], "", false),
            (&["Bram"], "1985", false),
            (&[], "1985-06-15", false),
        ];
        for (row, (given, birth, is_full)) in rows.into_iter().enumerate() {
            let later = stated(given, birth);
            assert_eq!(is_full, later.says_no_less_than(&earlier), "row {row}");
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
            let newborn = Stated::of(&patient);
            assert!(!newborn.tells(), "{named}");
            assert!(!newborn.is_first_named_as(&newborn), "{named}");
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
        let compared = |given, birth| stated(&[given], birth).nearest(held().iter());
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
