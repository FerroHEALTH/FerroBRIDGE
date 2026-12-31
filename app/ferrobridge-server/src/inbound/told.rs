// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a waiting event says: of whom an update is, and which patient a merge goes into. No
//! specification governs an inbound intake: our own design.

use fhir_types::codec::Value;

use super::order::Waiting;
use crate::identity_source::holder::{Compared, Stated};

/// The member of a merge statement that says whom its sender takes the survivor for.
const SURVIVOR: &str = "contained";

/// What the record of a message that states when it was recorded names as its source.
const TIMED: &str = "#EVN-2";

/// An event that waits, with what it says.
pub(super) struct Told<'a> {
    /// The event.
    pub(super) one: &'a Waiting,
    /// The record it carries.
    pub(super) patient: Value,
}

impl Told<'_> {
    /// Returns whether the updates among `later`, up to the next merge, say all that this update
    /// says: there is one, and each names the same person in the same way, states no less, a death
    /// among it, and is not older. A corrected name or birth date is applied by itself, since the next message is
    /// compared with whom the identity source has by then.
    pub(super) fn is_said_again<'b>(&self, later: impl Iterator<Item = &'b Told<'b>>) -> bool {
        if is_merge(&self.patient) {
            return false;
        }
        let stated = Stated::of(&self.patient);
        let is_dead = says_death(&self.patient);
        let is_again = |next: &Told<'_>| {
            let is_older =
                matches!((next.one.stamp, self.one.stamp), (Some(next), Some(this)) if next < this);
            let is_lost = is_dead && !says_death(&next.patient);
            let next = Stated::of(&next.patient);
            !is_older
                && !is_lost
                && next.says_no_less_than(&stated)
                && next.compared(&stated) == Compared::Same
        };
        let mut later = later.take_while(|next| !is_merge(&next.patient)).peekable();
        later.peek().is_some() && later.all(is_again)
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

/// Whether `patient`, a FHIR `Patient`, states that they died.
pub(super) fn says_death(patient: &Value) -> bool {
    patient.get("deceasedDateTime").is_some()
        || matches!(patient.get("deceasedBoolean"), Some(Value::Bool(true)))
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
pub(super) fn named_survivor(merge: &Value) -> Stated {
    let named = merge.get(SURVIVOR).and_then(Value::as_array);
    named
        .and_then(|named| named.first())
        .map_or_else(Stated::default, Stated::of)
}
