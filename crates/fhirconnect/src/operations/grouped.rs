// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a `RequestGroup` says of its requests in words, as each order holds it.
//!
//! A doctor or a pharmacist sees one order at a time, with nothing of the group around it. "Only
//! if the first medicine does not help" then says neither which medicine that is nor who says it.
//! So the words stand behind a lead of ours, which names the prescription, its other medicines
//! and whom the words are of, and they stand there unchanged and in quotes. No specification
//! governs the lead: our own design.

use fhir_types::codec::Value;

use crate::engine::bundle::Entry;
use crate::engine::bundle::resolve;
use crate::engine::medicine;
use crate::engine::member::name_of;
use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::Warning;

/// The type of the resource that joins the lines of a prescription.
pub(super) const GROUP: &str = "RequestGroup";

/// The members of an action that say something of its request in words, such as "only if the
/// cream does not help".
pub(super) const WORDS: [&str; 3] = ["title", "description", "textEquivalent"];

/// A group of requests.
#[derive(Debug)]
pub(super) struct Group {
    /// Its place among the entries.
    pub(super) place: usize,
    /// The place of the entry each action names, `None` for an action in words alone.
    pub(super) lines: Vec<Option<usize>>,
}

impl Group {
    /// Whether an action names the entry at `line`.
    pub(super) fn lists(&self, line: usize) -> bool {
        self.lines.contains(&Some(line))
    }

    /// Returns where the action that names the entry at `line` stands among the actions.
    pub(super) fn position(&self, line: usize) -> Option<usize> {
        self.lines.iter().position(|named| *named == Some(line))
    }
}

/// Words of a group.
#[derive(Debug)]
pub(super) struct Said {
    /// The element that says them.
    pub(super) path: String,
    /// The words.
    pub(super) words: String,
    /// Who says them, and of what.
    lead: String,
}

/// What the groups say of one request.
#[derive(Debug, Default)]
pub(super) struct Concerning {
    /// The words, each once.
    pub(super) said: Vec<Said>,
    /// What the order gets as a note, `None` when its request says it all.
    pub(super) note: Option<String>,
}

/// Returns the members of the list `name` of `held`.
fn list<'a>(held: &'a Value, name: &str) -> &'a [Value] {
    let members = held.get(name).and_then(Value::as_array);
    members.unwrap_or_default()
}

/// Returns the actions of `group`.
pub(super) fn actions(group: &Value) -> &[Value] {
    list(group, "action")
}

/// Returns the text of the member `name` of `held`.
pub(super) fn text<'a>(held: &'a Value, name: &str) -> Option<&'a str> {
    held.get(name)?.as_str()
}

/// Returns `path` of the group that `entry` holds.
pub(super) fn of_group((full_url, group): &Entry, path: &str) -> Location {
    let at = Location::default().with_fhir(format!("{GROUP}.{path}"));
    match (text(group, "id"), full_url) {
        (Some(id), _) => at.with_resource(format!("{GROUP}/{id}")),
        (None, Some(url)) => at.with_reference(url.clone()),
        (None, None) => at,
    }
}

/// Returns what `groups` say of the request at `line` of `entries`, `places` being those of the
/// requests of the prescription.
pub(super) fn concerning(
    entries: &[Entry],
    places: &[usize],
    groups: &[Group],
    line: usize,
) -> Concerning {
    let mut all = Concerning::default();
    let Some((_, request)) = entries.get(line) else {
        return all;
    };
    let own: Vec<&str> = (list(request, "note").iter())
        .filter_map(|note| text(note, "text"))
        .collect();
    let mut notes = Vec::new();
    for group in groups.iter().filter(|group| group.lists(line)) {
        let Some(held) = entries.get(group.place) else {
            continue;
        };
        let mut said = said_of(entries, held, (places, group), line);
        said.retain(|one| !all.said.iter().any(|before| before.words == one.words));
        // A reader who meets "only if A does not help" has to find the medicine that is A.
        let is_marked = prefix(&held.1, group, line).is_some() && has_words(&held.1);
        if said.is_empty() && !is_marked {
            continue;
        }
        let intro = introduced(entries, &held.1, (places, group), line);
        let new: Vec<&Said> = said.iter().filter(|one| !is_in(&own, &one.words)).collect();
        if !new.is_empty() || !own.iter().any(|note| note.contains(&intro)) {
            notes.push(told(&intro, &new));
        }
        all.said.extend(said);
    }
    all.note = Some(notes.join("\n")).filter(|note| !note.is_empty());
    all
}

/// Whether one of `notes` says `words` already: as a line or the whole of it, or quoted, as an
/// order that was read back has them.
fn is_in(notes: &[&str], words: &str) -> bool {
    let quoted = format!("\"{words}\"");
    (notes.iter()).any(|note| {
        *note == words || note.lines().any(|line| line == words) || note.contains(&quoted)
    })
}

/// Returns the note that gives `said` behind `intro`.
fn told(intro: &str, said: &[&Said]) -> String {
    let mut note = intro.to_owned();
    let mut lead = "";
    for one in said {
        if one.lead != lead {
            note.push(' ');
            note.push_str(&one.lead);
            note.push(':');
            lead = &one.lead;
        }
        note.push_str(" \"");
        note.push_str(&one.words);
        note.push('"');
    }
    note
}

/// Returns the words `held`, the entry of `group`, says of the request at `line`: the notes of the
/// group, and each action that names no medicine, concern all of its requests, and another
/// action the one it names.
fn said_of(
    entries: &[Entry],
    (full_url, held): &Entry,
    (places, group): (&[usize], &Group),
    line: usize,
) -> Vec<Said> {
    let mut found = Vec::new();
    for (at, note) in list(held, "note").iter().enumerate() {
        if let Some(words) = text(note, "text") {
            let by = match author(entries, full_url.as_deref(), note) {
                Author::Unstated => String::new(),
                Author::Unnamed => String::from(" by an author who is not named here"),
                Author::Named(name) => format!(" by {name}"),
            };
            let time = text(note, "time").map(|time| format!(" of {time}"));
            found.push(Said {
                path: format!("note[{at}].text"),
                words: words.to_owned(),
                lead: format!(
                    "A note with the prescription{by}{} says of all its medicines",
                    time.unwrap_or_default()
                ),
            });
        }
    }
    for (at, (action, named)) in actions(held).iter().zip(&group.lines).enumerate() {
        let is_of_all = named.is_none_or(|named| !places.contains(&named));
        if !is_of_all && *named != Some(line) {
            continue;
        }
        let lead = if is_of_all {
            "The sender says of all its medicines"
        } else {
            "The sender says of this medicine"
        };
        let words = (WORDS.iter()).filter_map(|name| Some((name, text(action, name)?)));
        found.extend(words.map(|(name, words)| Said {
            path: format!("action[{at}].{name}"),
            words: words.to_owned(),
            lead: lead.to_owned(),
        }));
    }
    let mut once: Vec<Said> = Vec::new();
    for one in found {
        if !once.iter().any(|before| before.words == one.words) {
            once.push(one);
        }
    }
    once
}

/// Whether `group` says anything in words.
fn has_words(group: &Value) -> bool {
    let is_said = |action: &Value| WORDS.iter().any(|name| text(action, name).is_some());
    !list(group, "note").is_empty() || actions(group).iter().any(is_said)
}

/// Returns the prefix `held`, the resource of `group`, gives the request at `line`.
// NOTE: R4 RequestGroup.action.prefix: "A user-visible prefix for the action."
fn prefix<'a>(held: &'a Value, group: &Group, line: usize) -> Option<&'a str> {
    text(actions(held).get(group.position(line)?)?, "prefix")
}

/// Returns the sentence that names the prescription of `held`, the resource of `group`, which of
/// its medicines the one at `line` is, by its prefix or else by its place when the group lists them
/// all, and the others in their order.
fn introduced(
    entries: &[Entry],
    held: &Value,
    (places, group): (&[usize], &Group),
    line: usize,
) -> String {
    let number = |held: &Value| Some(text(held.get("groupIdentifier")?, "value")?.to_owned());
    let number = number(held).or_else(|| number(&entries.get(line)?.1));
    let mut said = number.map_or_else(
        || String::from("This prescription"),
        |number| format!("Prescription {number}"),
    );
    let mut medicines: Vec<usize> = Vec::new();
    for named in group.lines.iter().flatten().copied() {
        if places.contains(&named) && !medicines.contains(&named) {
            medicines.push(named);
        }
    }
    // The words of a group may count: "only if the second medicine does not help". A group of a
    // part of the medicines cannot say which one of the prescription this is.
    let place = (medicines.iter().position(|named| *named == line))
        .filter(|_| medicines.len() > 1 && medicines.len() == places.len())
        .map(|at| format!("{} of {}", at.saturating_add(1), medicines.len()));
    if let Some(which) = prefix(held, group, line).map(str::to_owned).or(place) {
        said.push_str(", medicine ");
        said.push_str(&which);
    }
    let names: Vec<String> = (medicines.into_iter())
        .filter(|named| *named != line)
        .map(|other| {
            let name = medicine_of(entries, other)
                .unwrap_or_else(|| String::from("another medicine, not named"));
            match prefix(held, group, other) {
                Some(prefix) => format!("{prefix}: {name}"),
                None => name,
            }
        })
        .collect();
    if let Some((last, before)) = names.split_last() {
        said.push_str(", with ");
        if !before.is_empty() {
            said.push_str(&before.join("; "));
            said.push_str(" and ");
        }
        said.push_str(last);
    }
    said.push('.');
    said
}

/// Returns the name of the medicine of the request at `line` of `entries`.
fn medicine_of(entries: &[Entry], line: usize) -> Option<String> {
    let (full_url, request) = entries.get(line)?;
    if let Some(code) = request.get("medicationCodeableConcept") {
        let mut stated = fhir_types::codec::Object::new();
        stated.insert(String::from("code"), code.clone());
        return medicine::named(&Value::Object(stated), None);
    }
    let reference = request.get("medicationReference")?;
    let label = reference.as_object().and_then(medicine::label_of);
    let literal = text(reference, "reference").unwrap_or_default();
    let found = if let Some(id) = literal.strip_prefix('#') {
        (list(request, "contained").iter()).find(|one| text(one, "id") == Some(id))
    } else {
        named_by(entries, full_url.as_deref(), literal)
    };
    (found.and_then(|found| medicine::named(found, label))).or_else(|| label.map(str::to_owned))
}

/// Returns the one entry that `literal` of the resource at `referrer` names.
fn named_by<'a>(entries: &'a [Entry], referrer: Option<&str>, literal: &str) -> Option<&'a Value> {
    let [one] = resolve(entries, referrer, literal)[..] else {
        return None;
    };
    entries.get(one).map(|(_, held)| held)
}

/// Who wrote a note.
enum Author {
    /// The note does not say.
    Unstated,
    /// Somebody the Bundle does not name.
    Unnamed,
    /// The one of this name.
    Named(String),
}

/// Returns who wrote `note` of the group at `referrer`.
fn author(entries: &[Entry], referrer: Option<&str>, note: &Value) -> Author {
    if let Some(name) = text(note, "authorString") {
        return Author::Named(name.to_owned());
    }
    let Some(reference) = note.get("authorReference") else {
        return Author::Unstated;
    };
    let resource = || named_by(entries, referrer, text(reference, "reference")?);
    let name = (text(reference, "display").map(str::to_owned))
        .or_else(|| name_of(resource()?))
        // A role has no name of its own (R4 `PractitionerRole.practitioner`).
        .or_else(|| Some(text(resource()?.get("practitioner")?, "display")?.to_owned()));
    name.map_or(Author::Unnamed, Author::Named)
}

/// Returns what the sender is told of the words that `entry`, a group of `entries`, says.
///
/// Each stands in a comment alone, and an author that nothing names is not stored.
pub(super) fn told_of(entries: &[Entry], entry: &Entry) -> Vec<Warning> {
    let (full_url, held) = entry;
    let mut all = Vec::new();
    for (at, note) in list(held, "note").iter().enumerate() {
        if text(note, "text").is_some() {
            let path = format!("note[{at}].text");
            all.push(Warning::new(Loss::InComment, of_group(entry, &path)));
        }
        if matches!(author(entries, full_url.as_deref(), note), Author::Unnamed) {
            let path = format!("note[{at}].authorReference");
            all.push(Warning::new(Loss::NotStored, of_group(entry, &path)));
        }
    }
    for (at, action) in actions(held).iter().enumerate() {
        for name in WORDS.iter().filter(|name| text(action, name).is_some()) {
            let path = format!("action[{at}].{name}");
            all.push(Warning::new(Loss::InComment, of_group(entry, &path)));
        }
    }
    all
}
