// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a waiting event says: of whom an update is, and which patient a merge goes into. No
//! specification governs an inbound intake: our own design.

use fhir_types::codec::Value;

use super::order::Waiting;
use crate::identity::death::Death;
use crate::identity::placed::Digest;
use crate::identity_source::holder::Stated;

/// The member of a merge statement that says whom its sender takes the survivor for.
const SURVIVOR: &str = "contained";

/// What the record of a message that states when it was recorded names as its source.
const TIMED: &str = "#EVN-2";

/// The member of the registration of a refused message that says so, with the visit whose discharge
/// the message is.
const ASKED: &str = "text";

/// The members of a `Patient` that say which child of several they are.
const BORN_AMONG: [&str; 2] = ["multipleBirthInteger", "multipleBirthBoolean"];

/// `Patient.deceasedBoolean`.
const DECEASED: &str = "deceasedBoolean";

/// `Patient.deceasedDateTime`.
const DECEASED_AT: &str = "deceasedDateTime";

/// An event that waits, with what it says.
pub(super) struct Told<'a> {
    /// The event.
    pub(super) one: &'a Waiting,
    /// The record it carries.
    pub(super) patient: Value,
    /// Whether it was applied already, while a person is asked about one before it.
    pub(super) is_passed: bool,
}

impl Told<'_> {
    /// Whether what came after it waits for it: a merge, or an event that a person decides about.
    pub(super) fn lets_nothing_by(&self) -> bool {
        is_merge(&self.patient) || self.one.is_held || self.one.is_behind_discarded
    }

    /// Whether it was recorded before `since`, when both times are known.
    pub(super) fn is_older_than(&self, since: Option<jiff::Timestamp>) -> bool {
        matches!((self.one.stamp, since), (Some(this), Some(since)) if this < since)
    }

    /// Returns whether the updates among `later`, up to the next merge, say all that this update
    /// says: there is one, and each names the same person in the same way, states no less, a death
    /// among it, and is not older. A corrected name or birth date is applied by itself, since the next message is
    /// compared with whom the identity source has by then.
    pub(super) fn is_said_again<'b>(&self, later: impl Iterator<Item = &'b Told<'b>>) -> bool {
        if is_merge(&self.patient) {
            return false;
        }
        let mut later = later.take_while(|next| !is_merge(&next.patient)).peekable();
        later.peek().is_some() && later.all(|next| self.is_all_said_by(next))
    }

    /// Whether `next`, an update that came later, says all that this update says, a death among it.
    fn is_all_said_by(&self, next: &Told<'_>) -> bool {
        let is_lost = says_death(&self.patient) && !says_death(&next.patient);
        !is_lost && self.is_of_the_person(next)
    }

    /// Whether this update and `next`, one that is not older, name one person in one way, and `next`
    /// states every number this one does. Two children born together can share a name, so nothing less
    /// than the same names, birth date, sex and order of birth is one person, unless this leaves out
    /// the name or the birth date.
    pub(super) fn is_of_the_person(&self, next: &Told<'_>) -> bool {
        let is_older =
            matches!((next.one.stamp, self.one.stamp), (Some(next), Some(this)) if next < this);
        let is_one = Stated::of(&self.patient).is_said_by(&Stated::of(&next.patient));
        !is_older && is_one && self.can_be_replaced_by(next)
    }

    /// Whether `next` says the same order of birth, and states a number of every identifier system this
    /// update states one of: without that the two can be two children born together.
    pub(super) fn can_be_replaced_by(&self, next: &Told<'_>) -> bool {
        let is_as = |member: &&str| self.patient.get(member) == next.patient.get(member);
        if !BORN_AMONG.iter().all(is_as) {
            return false;
        }
        let (this, next) = (systems(&self.patient), systems(&next.patient));
        this.iter().all(|system| next.contains(system))
    }

    /// Whether one of `later` passed a question before this update and says all that this one says,
    /// so that applying this one now would only take back what the later one brought.
    pub(super) fn is_overtaken<'b>(&self, mut later: impl Iterator<Item = &'b Told<'b>>) -> bool {
        !self.is_passed
            && !is_merge(&self.patient)
            && later.any(|next| next.is_passed && self.is_all_said_by(next))
    }

    /// Whether one of `before`, which came before this update, is a merge that ended the number, and
    /// this does not say that it was recorded before that merge.
    // NOTE: HL7 v2.5.1 §3.3.40 (A40) does not say who may have the number that ends afterwards:
    // our own design; EVN-2 orders the two where both state it, and MSH-7, when a message was made
    // or sent again, orders nothing.
    pub(super) fn is_since_a_merge<'b>(
        &self,
        mut before: impl Iterator<Item = &'b Told<'b>>,
    ) -> bool {
        before.any(|one| {
            let are_timed = is_timed(&self.patient) && is_timed(&one.patient);
            let times = self.one.stamp.zip(one.one.stamp).filter(|_| are_timed);
            is_merge(&one.patient) && times.is_none_or(|(this, merge)| this >= merge)
        })
    }
}

/// Returns the identifier systems `patient` has a number of.
fn systems(patient: &Value) -> Vec<&str> {
    let numbers = patient.get("identifier").and_then(Value::as_array);
    numbers
        .unwrap_or_default()
        .iter()
        .filter_map(|number| number.get("system").and_then(Value::as_str))
        .collect()
}

/// Whether `patient`, a FHIR `Patient`, states that they died.
pub(crate) fn says_death(patient: &Value) -> bool {
    patient.get(DECEASED_AT).is_some() || matches!(patient.get(DECEASED), Some(Value::Bool(true)))
}

/// Whether `patient` states that they died or that they did not.
pub(super) fn speaks_of_death(patient: &Value) -> bool {
    says_death(patient) || patient.get(DECEASED).is_some()
}

/// Returns the death `patient` states, `None` when it states none.
pub(super) fn death_of(patient: &Value) -> Option<Death> {
    let time = patient.get(DECEASED_AT).and_then(Value::as_str);
    says_death(patient).then(|| Death {
        time: time.map(str::to_owned),
    })
}

/// Writes into `patient` the death that `stands`, at its time when one is known. Without one, a
/// death that a newer message took back leaves the record, and a statement that the patient is not
/// dead stays.
pub(crate) fn follow(patient: &mut Value, stands: Option<&Death>) {
    let Value::Object(patient) = patient else {
        return;
    };
    patient.remove(DECEASED_AT);
    if stands.is_some() || patient.get(DECEASED) == Some(&Value::Bool(true)) {
        patient.remove(DECEASED);
    }
    match stands {
        Some(Death { time: Some(time) }) => {
            patient.insert(String::from(DECEASED_AT), Value::String(time.clone()));
        }
        Some(Death { time: None }) => {
            patient.insert(String::from(DECEASED), Value::Bool(true));
        }
        None => {}
    }
}

/// Returns `patient` with the `members` that `other` states.
pub(super) fn with_members(patient: &Value, other: &Value, members: &[&str]) -> Value {
    let mut patient = patient.clone();
    if let Value::Object(patient) = &mut patient {
        for name in members.iter().copied() {
            if let Some(value) = other.get(name) {
                patient.insert(String::from(name), value.clone());
            }
        }
    }
    patient
}

/// Notes in `patient`, the registration of a message that is refused, that nothing of it was noted
/// under the number, and the visit whose `discharge` the message is. Nothing of it goes to the
/// identity source.
pub(crate) fn note_asked(patient: &mut Value, discharge: Option<&Digest>) {
    if let Value::Object(patient) = patient {
        let visit = discharge.map_or_else(String::new, ToString::to_string);
        patient.insert(String::from(ASKED), Value::String(visit));
    }
}

/// The refused message a registration is of.
pub(super) struct Refused {
    /// The visit whose discharge it is, `None` when it is none.
    pub(super) discharge: Option<Digest>,
}

/// Returns the refused message that `patient` is the registration of, `None` when their message was
/// not refused.
pub(super) fn refused_of(patient: &Value) -> Option<Refused> {
    let visit = patient.get(ASKED).and_then(Value::as_str)?;
    Some(Refused {
        discharge: (!visit.is_empty()).then(|| Digest::spelled(visit)),
    })
}

/// Returns whether `patient` is the statement that it was merged into another one.
pub(super) fn is_merge(patient: &Value) -> bool {
    let links = patient.get("link").and_then(Value::as_array);
    links.is_some_and(|links| links.iter().any(is_replaced_by))
}

/// Returns whether `link` names the patient that takes this one's place (R4 `link-type`).
pub(super) fn is_replaced_by(link: &Value) -> bool {
    link.get("type").and_then(Value::as_str) == Some("replaced-by")
}

/// Notes in `patient` that its message states when it was recorded (EVN-2), and not only when the
/// message was made. Nothing of it goes to the identity source.
pub(crate) fn note_timed(patient: &mut Value) {
    if let Value::Object(patient) = patient {
        let mut meta = fhir_types::codec::Object::new();
        meta.insert(String::from("source"), Value::String(String::from(TIMED)));
        patient.insert(String::from("meta"), Value::Object(meta));
    }
}

/// Whether the message of `patient` states when it was recorded.
fn is_timed(patient: &Value) -> bool {
    let source = patient.get("meta").and_then(|meta| meta.get("source"));
    source.and_then(Value::as_str) == Some(TIMED)
}

/// Notes in `merge`, the statement that a patient was merged, the name and the birth date of the
/// `survivor` its message states. Nothing of it goes to the identity source.
pub(crate) fn name_survivor(merge: &mut Value, survivor: &Value) {
    let Value::Object(merge) = merge else {
        return;
    };
    let mut named = fhir_types::codec::Object::new();
    named.insert(
        String::from("resourceType"),
        Value::String(String::from("Patient")),
    );
    for name in ["name", "birthDate"] {
        if let Some(value) = survivor.get(name) {
            named.insert(String::from(name), value.clone());
        }
    }
    let named = Value::Array(vec![Value::Object(named)]);
    merge.insert(String::from(SURVIVOR), named);
}

/// Returns what `merge` states of the patient it goes into, which can be nothing.
pub(crate) fn named_survivor(merge: &Value) -> Stated {
    let named = merge.get(SURVIVOR).and_then(Value::as_array);
    named
        .and_then(|named| named.first())
        .map_or_else(Stated::default, Stated::of)
}
