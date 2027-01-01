// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The entries a patient summary lists, gathered from every composition of a
//! record (features `openehr` and `patient-summary`).
//!
//! An entry is found by its archetype, wherever it stands: in FerroBRIDGE's
//! patient summary template, in another template, under any section or under
//! none. [`gather`] places each in the section of the patient summary
//! template its archetype feeds ([`SOURCES`]) and answers one [`Run`] per
//! composition the EPS project maps, so an entry of another template is
//! mapped by the same mappings. What it finds and cannot place it names
//! ([`Unplaced`]), so a document says what it leaves out.
//!
//! No specification ties an entry to a section of the source record (the IPS
//! guide 2.0.1 and draft `EEHRxF` Annex IV describe the document's own
//! sections): the rules here are our own design.
//!
//! [`SOURCES`]: crate::crosswalk::patient_summary::SOURCES

#![expect(
    clippy::disallowed_types,
    reason = "a composition of any template is read as canonical JSON, which no one model types"
)]

mod drafts;
pub mod quoted;
mod same;
mod stated;

use std::collections::BTreeMap;
use std::fmt;

use openehr_mapping_core::composition::filled::Stated;
use openehr_mapping_core::subject;
use openehr_mapping_core::subject::Subject;
use serde_json::{Map, Value, json};

use crate::crosswalk::patient_summary::PATIENT_SUMMARY_TEMPLATE;
use quoted::Quoted;
use same::Listed;

/// The archetype of an ad hoc section.
const ADHOC: &str = "openEHR-EHR-SECTION.adhoc.v1";
/// The archetype of the vaccination list section.
const VACCINATIONS: &str = "openEHR-EHR-SECTION.immunisation_list.v0";
/// The template the shipped `hl7v2-vaccination` project writes, whose every
/// medication action is a vaccination.
const VACCINATION_TEMPLATE: &str = "ferrobridge_vaccination.v1.0.0";
/// The archetype of a problem or diagnosis.
const PROBLEM: &str = "openEHR-EHR-EVALUATION.problem_diagnosis.v1";
/// The archetype of the status of a problem or diagnosis.
const QUALIFIER: &str = "openEHR-EHR-CLUSTER.problem_qualifier.v2";
/// The archetype of a medication action, a medicine taken or a vaccine given.
const MEDICATION: &str = "openEHR-EHR-ACTION.medication.v1";
/// The archetype of the statement that a whole class of items is excluded.
const EXCLUSION: &str = "openEHR-EHR-EVALUATION.exclusion_global.v1";

/// One section of the patient summary template and the archetypes it lists.
#[derive(Debug, PartialEq, Eq)]
struct Home {
    /// The slice of the document section it feeds.
    slice: &'static str,
    /// The name the template gives the section.
    name: &'static str,
    /// The section's archetype.
    section: &'static str,
    /// The archetypes of the entries it lists.
    archetypes: &'static [&'static str],
}

/// The problem list.
static PROBLEMS: Home = Home {
    slice: "sectionProblems",
    name: "Problem list",
    section: ADHOC,
    archetypes: &[PROBLEM],
};

/// The past problems.
static PAST_PROBLEMS: Home = Home {
    slice: "sectionPastProblems",
    name: "Past problems",
    section: ADHOC,
    archetypes: &[PROBLEM],
};

/// The medication summary.
static MEDICATIONS: Home = Home {
    slice: "sectionMedications",
    name: "Medication summary",
    section: ADHOC,
    archetypes: &["openEHR-EHR-INSTRUCTION.medication_order.v3", MEDICATION],
};

/// The immunisations.
static IMMUNISATIONS: Home = Home {
    slice: "sectionImmunizations",
    name: "Immunisations",
    section: VACCINATIONS,
    archetypes: &[MEDICATION],
};

/// The allergies and intolerances.
static ALLERGIES: Home = Home {
    slice: "sectionAllergies",
    name: "Allergies and intolerances",
    section: ADHOC,
    archetypes: &["openEHR-EHR-EVALUATION.adverse_reaction_risk.v2"],
};

/// The history of procedures.
static PROCEDURES: Home = Home {
    slice: "sectionProceduresHx",
    name: "History of procedures",
    section: ADHOC,
    archetypes: &["openEHR-EHR-ACTION.procedure.v1"],
};

/// The medical devices.
static DEVICES: Home = Home {
    slice: "sectionMedicalDevices",
    name: "Medical devices",
    section: ADHOC,
    archetypes: &["openEHR-EHR-EVALUATION.device_summary.v0"],
};

/// Every section the template lists entries in.
static HOMES: [&Home; 7] = [
    &PROBLEMS,
    &PAST_PROBLEMS,
    &MEDICATIONS,
    &IMMUNISATIONS,
    &ALLERGIES,
    &PROCEDURES,
    &DEVICES,
];

/// The composition an entry comes from.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Origin {
    /// The composition's name.
    pub name: Option<String>,
    /// The start time of its context, as recorded; `None` when nobody stated
    /// one.
    pub started: Option<String>,
}

// NOTE: no specification governs this: our own design; a composition's name can say what a
// patient was treated for, so it never reaches a log.
impl fmt::Debug for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Origin").finish_non_exhaustive()
    }
}

impl Origin {
    /// Reads the origin of `composition`.
    fn of(composition: &Value) -> Self {
        Self {
            name: composition
                .pointer("/name/value")
                .and_then(Value::as_str)
                .map(str::to_owned),
            started: Stated::start_in(composition).map(str::to_owned),
        }
    }

    /// The composition by its name and the day it was started, for a
    /// document's narrative.
    fn shown(&self) -> String {
        let name = self.name.as_deref().unwrap_or("an unnamed document");
        // NOTE: ISO 8601 extended format opens with the ten characters of the date.
        match self.started.as_deref() {
            Some(started) => format!("{name}, {}", started.get(..10).unwrap_or(started)),
            None => format!("{name}, with no date"),
        }
    }
}

/// Why an entry the record holds is not listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Why {
    /// It is of another version or a specialisation of an archetype the
    /// summary lists, which no mapping reads.
    Unmapped,
    /// The mapping refused it.
    Refused,
    /// It is a medication action outside a medication and a vaccination
    /// section, so nothing says whether it is a medicine or a vaccine.
    MedicineOrVaccine,
    /// Its subject is another person than the patient (RM Release-1.1.0
    /// `ENTRY.subject`), such as a relative.
    OtherSubject,
    /// It is a procedure that is planned, requested, scheduled or postponed,
    /// so it is none the patient underwent.
    Planned,
    /// It stands in a draft its author has not finished, with no finished
    /// version below it (RM Release-1.1.0 Common, §Version Lifecycle).
    Draft,
    /// It stands in a composition marked `inactive`, which can still hold
    /// something true (RM development Common, 6.3.1.2).
    Inactive,
    /// It is a problem the record marks as refuted, so it is none of the
    /// patient's.
    Refuted,
}

/// An entry the record holds and the document does not list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unplaced {
    /// The slice of the section it would stand in.
    pub slice: &'static str,
    /// Its archetype.
    pub archetype: String,
    /// Why it is not listed.
    pub why: Why,
}

/// A statement of the record that the patient has none of what a section
/// lists, or none of one type of it.
#[derive(Clone, PartialEq, Eq)]
pub struct Exclusion {
    /// The slice of the section it is about.
    pub slice: &'static str,
    /// The statement as recorded.
    text: String,
    /// The composition that holds it.
    origin: Origin,
    /// Whether it is about everything the section lists.
    whole: bool,
}

impl fmt::Debug for Exclusion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Exclusion")
            .field("slice", &self.slice)
            .finish_non_exhaustive()
    }
}

impl Exclusion {
    /// Whether the statement says that the patient has nothing at all of what
    /// the section lists, and not only that one type is missing.
    #[must_use]
    pub const fn is_of_all(&self) -> bool {
        self.whole
    }

    /// The narrative line that quotes the statement with its source.
    #[must_use]
    pub fn line(&self) -> String {
        format!(
            "The record states: \u{201c}{}\u{201d} ({}).",
            self.text,
            self.origin.shown()
        )
    }
}

/// One composition of the patient summary template for the EPS project to
/// map: one the record holds, or one entry of another composition placed in
/// the section its archetype feeds.
#[derive(Clone)]
pub struct Run {
    /// The composition the entries come from.
    origin: Origin,
    /// The composition to map.
    composition: Value,
    /// The archetype and the section of each entry it holds.
    entries: Vec<(&'static Home, String)>,
    /// Whether the record holds the composition as it is.
    own: bool,
}

impl fmt::Debug for Run {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Run")
            .field("entries", &self.entries.len())
            .field("own", &self.own)
            .finish_non_exhaustive()
    }
}

impl Run {
    /// The composition to map, canonical JSON.
    #[must_use]
    pub fn composition(&self) -> String {
        self.composition.to_string()
    }

    /// The run of each entry on its own, for a composition the mapping
    /// refuses as a whole; empty when it holds one entry alone.
    #[must_use]
    pub fn apart(&self) -> Vec<Self> {
        if !self.own {
            return Vec::new();
        }
        placed(&self.composition)
            .into_iter()
            .map(|(home, entry)| housed(&self.composition, home, entry))
            .collect()
    }

    /// The entries of this run, each as one the mapping refused.
    #[must_use]
    pub fn refused(&self) -> Vec<Unplaced> {
        self.entries
            .iter()
            .map(|(home, archetype)| Unplaced {
                slice: home.slice,
                archetype: archetype.clone(),
                why: Why::Refused,
            })
            .collect()
    }

    /// How many archetyped clusters the entries carry in a slot, which the
    /// patient summary template fills with none, so the mapping reads none.
    #[must_use]
    pub fn slotted(&self) -> usize {
        fn clusters(value: &Value) -> usize {
            match value {
                Value::Object(object) => {
                    let own = object
                        .get("archetype_node_id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| id.starts_with("openEHR-EHR-CLUSTER."));
                    object
                        .values()
                        .map(clusters)
                        .fold(usize::from(own), usize::saturating_add)
                }
                Value::Array(items) => items.iter().map(clusters).fold(0, usize::saturating_add),
                _ => 0,
            }
        }
        self.composition.get("content").map_or(0, clusters)
    }

    /// The narrative line that names where `count` entries of a section come
    /// from.
    #[must_use]
    pub fn source_line(&self, count: usize) -> String {
        let entries = if count == 1 { "entry" } else { "entries" };
        format!("{count} {entries} from: {}.", self.origin.shown())
    }

    /// Whether the record holds the composition as it is, in the patient
    /// summary template.
    #[must_use]
    pub const fn is_own(&self) -> bool {
        self.own
    }
}

/// What a record holds for a patient summary.
#[derive(Debug, Clone, Default)]
pub struct Gathered {
    /// The compositions to map, those of the patient summary template first.
    pub runs: Vec<Run>,
    /// The entries no run holds.
    pub unplaced: Vec<Unplaced>,
    /// The statements that the patient has none.
    pub exclusions: Vec<Exclusion>,
    /// The entries no document can hold, in the words of the record.
    pub quoted: Vec<Quoted>,
    /// How many documents of each section have a later version that is not
    /// finished.
    rewritten: BTreeMap<&'static str, usize>,
}

/// Gathers the entries a patient summary lists from `compositions`, every
/// current composition of one record in canonical JSON.
///
/// An entry two compositions hold is listed once only when the record proves
/// it is one entry: both carry the same `LOCATABLE.uid`, or the same
/// identifier of the same originating system (`FEEDER_AUDIT`), and record the
/// same content. A `LINK` proves nothing of the kind, since it relates two
/// items and does not say they are one. Otherwise both are listed, each with
/// its source, because a fact read twice harms less than one left out.
#[must_use]
pub fn gather(compositions: &[Value]) -> Gathered {
    let mut gathered = Gathered::default();
    let mut listed = Listed::default();
    let (own, other): (Vec<&Value>, Vec<&Value>) =
        compositions.iter().partition(|held| is_own(held));
    for &composition in &own {
        let mut entries: Vec<(&'static Home, String)> = Vec::new();
        for (home, entry) in placed(composition) {
            let _repeated = listed.add(entry);
            entries.extend(archetype_of(entry).map(|archetype| (home, archetype.to_owned())));
        }
        if !entries.is_empty() {
            gathered.runs.push(Run {
                origin: Origin::of(composition),
                composition: composition.clone(),
                entries,
                own: true,
            });
        }
    }
    for composition in own.into_iter().chain(other) {
        for (home, entry) in entries_of(composition) {
            if is_own(composition) && mapped_in_place(composition, home, entry) {
                continue;
            }
            elsewhere(composition, home, entry, &mut listed, &mut gathered);
        }
    }
    gathered
}

/// Places the entry `entry` of `composition`, which stands under the section
/// `home` when that is one of the template's.
fn elsewhere<'a>(
    composition: &'a Value,
    home: Option<&'static Home>,
    entry: &'a Value,
    listed: &mut Listed<'a>,
    gathered: &mut Gathered,
) {
    let Some(archetype) = archetype_of(entry) else {
        return;
    };
    let lists: Vec<&'static Home> = HOMES
        .iter()
        .copied()
        .filter(|home| home.archetypes.iter().any(|held| alike(held, archetype)))
        .collect();
    if lists.is_empty() {
        if alike(EXCLUSION, archetype) && is_about_patient(entry) {
            excluded(composition, entry, archetype, gathered);
        }
        return;
    }
    let mut name = |homes: &[&'static Home], why: Why| {
        gathered.unplaced.extend(homes.iter().map(|home| Unplaced {
            slice: home.slice,
            archetype: archetype.to_owned(),
            why,
        }));
    };
    let mapped = lists
        .iter()
        .any(|home| home.archetypes.iter().any(|held| exact(held, archetype)));
    // The two problem sections list one archetype, so an entry named for them is named once.
    // NOTE: no specification governs this: our own design; the CKM has no published archetype that
    // marks a medication action as a vaccination, so the template it was recorded with says it.
    let home = home.or_else(|| {
        (template_of(composition) == Some(VACCINATION_TEMPLATE)).then_some(&IMMUNISATIONS)
    });
    let sections: Vec<&'static Home> = match home.filter(|home| lists.contains(home)) {
        Some(home) => vec![home],
        None if exact(PROBLEM, archetype) && is_past(entry) => vec![&PAST_PROBLEMS],
        None => lists
            .into_iter()
            .filter(|home| **home != PAST_PROBLEMS)
            .collect(),
    };
    if !is_about_patient(entry) {
        name(&sections, Why::OtherSubject);
    } else if !mapped {
        name(&sections, Why::Unmapped);
    } else if stated::is_planned(entry) {
        name(&sections, Why::Planned);
    } else if let Some(text) = stated::never_had(entry) {
        gathered
            .exclusions
            .extend(sections.iter().map(|home| Exclusion {
                slice: home.slice,
                text: text.clone(),
                origin: Origin::of(composition),
                whole: false,
            }));
    } else if is_refuted(entry) {
        name(&sections, Why::Refuted);
    } else if let Some(text) = stated::without_clinical_status(entry) {
        if listed.add(entry) {
            gathered.quoted.extend(sections.iter().map(|home| Quoted {
                slice: home.slice,
                text: text.clone(),
                origin: Origin::of(composition),
            }));
        }
    } else if let [home] = *sections.as_slice() {
        if listed.add(entry) {
            gathered.runs.push(housed(composition, home, entry));
        }
    } else {
        name(&sections, Why::MedicineOrVaccine);
    }
}

/// The narrative lines that count and name `unplaced`, all of one section,
/// by archetype and never by value.
#[must_use]
pub fn lines(unplaced: &[Unplaced]) -> Vec<String> {
    let count = |why: &[Why]| {
        unplaced
            .iter()
            .filter(|held| why.contains(&held.why))
            .count()
    };
    let mut lines = Vec::new();
    let unread = [Why::Unmapped, Why::Refused];
    let more = count(&unread);
    if more > 0 {
        let mut named: BTreeMap<&str, usize> = BTreeMap::new();
        for held in unplaced.iter().filter(|held| unread.contains(&held.why)) {
            let of = named.entry(held.archetype.as_str()).or_default();
            *of = of.saturating_add(1);
        }
        let named: Vec<String> = named
            .into_iter()
            .map(|(archetype, count)| format!("{count} of {archetype}"))
            .collect();
        lines.push(format!(
            "{} in the record and not in this summary: {}.",
            counted(more, "more entry is", "more entries are"),
            named.join(", ")
        ));
    }
    let either = count(&[Why::MedicineOrVaccine]);
    if either > 0 {
        lines.push(format!(
            "{} in the record without saying whether it is a medicine or a vaccine, and not in this summary.",
            counted(either, "medication action is", "medication actions are")
        ));
    }
    let others = count(&[Why::OtherSubject]);
    if others > 0 {
        lines.push(format!(
            "{} in the record about another person than the patient, and not in this summary.",
            counted(others, "entry is", "entries are")
        ));
    }
    let planned = count(&[Why::Planned]);
    if planned > 0 {
        lines.push(format!(
            "{} in the record as planned and not as performed, and not in this summary.",
            counted(planned, "procedure is", "procedures are")
        ));
    }
    let drafts = count(&[Why::Draft]);
    if drafts > 0 {
        lines.push(format!(
            "{} in a draft its author has not finished, and not in this summary.",
            counted(drafts, "entry is", "entries are")
        ));
    }
    let inactive = count(&[Why::Inactive]);
    if inactive > 0 {
        lines.push(format!(
            "{} in a document marked as no longer valid for use, and not in this summary. Such a document can still hold something true, for instance when it was closed at a discharge: look in the record itself.",
            counted(inactive, "entry is", "entries are")
        ));
    }
    let refuted = count(&[Why::Refuted]);
    if refuted > 0 {
        lines.push(format!(
            "{} in the record marked as refuted, and not in this summary.",
            counted(refuted, "problem is", "problems are")
        ));
    }
    lines
}

/// `count` with the words for one or for several.
fn counted(count: usize, one: &str, several: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { several })
}

/// Whether `composition` is of FerroBRIDGE's patient summary template.
fn is_own(composition: &Value) -> bool {
    template_of(composition) == Some(PATIENT_SUMMARY_TEMPLATE)
}

/// The id of the template `composition` was recorded with.
fn template_of(composition: &Value) -> Option<&str> {
    composition
        .pointer("/archetype_details/template_id/value")
        .and_then(Value::as_str)
}

/// The entries of `composition`, of the patient summary template, with the
/// section that holds each when the project maps it in place.
fn placed(composition: &Value) -> Vec<(&'static Home, &Value)> {
    entries_of(composition)
        .into_iter()
        .filter(|(home, entry)| mapped_in_place(composition, *home, entry))
        .filter_map(|(home, entry)| Some((home?, entry)))
        .collect()
}

/// Whether the EPS project maps `entry` where `composition`, of the patient
/// summary template, holds it: directly in a section of the composition's
/// content that lists its archetype.
fn mapped_in_place(composition: &Value, home: Option<&'static Home>, entry: &Value) -> bool {
    let (Some(home), Some(archetype)) = (home, archetype_of(entry)) else {
        return false;
    };
    home.archetypes.iter().any(|held| exact(held, archetype))
        && is_about_patient(entry)
        && !stated::is_planned(entry)
        && stated::never_had(entry).is_none()
        && !is_refuted(entry)
        && stated::without_clinical_status(entry).is_none()
        && items(composition, "content").any(|section| {
            home_of(section) == Some(home)
                && items(section, "items").any(|held| std::ptr::eq(held, entry))
        })
}

/// The members of the list `attribute` of `node`.
fn items<'a>(node: &'a Value, attribute: &str) -> impl Iterator<Item = &'a Value> {
    node.get(attribute)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// Every entry of `composition` in document order, with the nearest section
/// above it that is one of the template's.
fn entries_of(composition: &Value) -> Vec<(Option<&'static Home>, &Value)> {
    fn walk<'a>(
        node: &'a Value,
        home: Option<&'static Home>,
        found: &mut Vec<(Option<&'static Home>, &'a Value)>,
    ) {
        if node.get("_type").and_then(Value::as_str) == Some("SECTION") {
            let home = home_of(node).or(home);
            for item in items(node, "items") {
                walk(item, home, found);
            }
        } else {
            found.push((home, node));
        }
    }
    let mut found = Vec::new();
    for node in items(composition, "content") {
        walk(node, None, &mut found);
    }
    found
}

/// The section of the template that `section` is, by its archetype and, for
/// an ad hoc section, its name.
fn home_of(section: &Value) -> Option<&'static Home> {
    let archetype = archetype_of(section)?;
    let name = section.pointer("/name/value").and_then(Value::as_str);
    HOMES.iter().copied().find(|home| {
        exact(home.section, archetype) && (home.section != ADHOC || name == Some(home.name))
    })
}

/// The archetype id at the root of `node`.
fn archetype_of(node: &Value) -> Option<&str> {
    node.get("archetype_node_id")
        .and_then(Value::as_str)
        .filter(|id| id.starts_with("openEHR-EHR-"))
}

/// Whether `held` is the archetype `id` names, by its interface id or a full
/// id of the same major version (BASE `master07-referencing` §Referencing).
fn exact(id: &str, held: &str) -> bool {
    held.strip_prefix(id)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// Whether `held` is the archetype `id` names, another version of it or a
/// specialisation of either.
fn alike(id: &str, held: &str) -> bool {
    /// The id up to its concept, without the specialisations.
    fn concept(id: &str) -> Option<&str> {
        let (class, rest) = id.split_once('.')?;
        let concept = rest.split(['.', '-']).next()?;
        id.get(..class.len().checked_add(1)?.checked_add(concept.len())?)
    }
    concept(id).is_some_and(|own| concept(held) == Some(own))
}

/// Whether `entry` is about the patient ([`subject::of_entry`]). One that does
/// not say whom it is about is nobody's, so never the patient's.
fn is_about_patient(entry: &Value) -> bool {
    subject::of_entry(entry) == Ok(Subject::Patient)
}

/// Whether the record marks the problem `entry` as refuted
/// (`problem_qualifier.v2` `at0088`): the diagnosis was "disproved with a high
/// level of clinical certainty", so it is no problem of the patient. The EPS
/// problem section lists the problems "currently being monitored".
fn is_refuted(entry: &Value) -> bool {
    qualifiers(entry).contains(&"at0088")
}

/// Whether the problem `entry` is over, as the mapping of its
/// `clinicalStatus` decides it.
///
/// A stated status wins over a date, since `problem_diagnosis.v1` `at0030` is
/// the date "of resolution or remission": an illness that relapsed after it is
/// a current one. An illness in remission stays among the current ones, as it
/// can return, and so does one of which a part in words may say that it did. No
/// specification says which list a problem belongs in: our own design.
fn is_past(entry: &Value) -> bool {
    /// Resolved, and Past.
    const OVER: [&str; 2] = ["at0084", "at0061"];
    /// Relapsed, and In remission.
    const RETURNING: [&str; 2] = ["at0097", "at0090"];
    /// Inactive.
    const INACTIVE: &str = "at0027";
    /// Active, Current, Not resolving, Resolving, Not in remission, and
    /// Ongoing: each says that the illness is still there.
    const PRESENT: [&str; 6] = ["at0026", "at0062", "at0086", "at0085", "at0092", "at0035"];
    let codes = qualifiers(entry);
    let states = |wanted: &[&str]| wanted.iter().any(|code| codes.contains(code));
    if is_staged_in_words(entry) {
        false
    } else if states(&OVER) {
        true
    } else if states(&RETURNING) {
        false
    } else if states(&[INACTIVE]) {
        true
    } else {
        !states(&PRESENT) && is_dated(entry)
    }
}

/// Whether the problem `entry` holds a date of resolution or remission
/// (`problem_diagnosis.v1` `at0030`).
fn is_dated(entry: &Value) -> bool {
    details(entry).any(|item| {
        item.get("archetype_node_id").and_then(Value::as_str) == Some("at0030")
            && item.get("value").is_some()
    })
}

/// Whether the problem `entry` says in words, or in a code of another terminology,
/// how the illness stands: its resolution phase, its remission status or its
/// episodicity (`problem_qualifier.v2` `at0083`, `at0089` and `at0001`).
///
/// The mapping sends no `clinicalStatus` that ends the illness then
/// ([`fhirconnect::engine::library::guard::STAGE_IN_CODES`]).
fn is_staged_in_words(entry: &Value) -> bool {
    /// The parts that say whether the illness is still there.
    const STAGES: [&str; 3] = ["at0083", "at0089", "at0001"];
    qualified(entry).any(|element| {
        let node = element.get("archetype_node_id").and_then(Value::as_str);
        let terminology = element.pointer("/value/defining_code/terminology_id/value");
        node.is_some_and(|node| STAGES.contains(&node))
            && element.get("value").is_some()
            && terminology.and_then(Value::as_str) != Some("local")
    })
}

/// The elements of the qualifier of the problem `entry`.
fn qualified(entry: &Value) -> impl Iterator<Item = &Value> {
    details(entry)
        .filter(|item| archetype_of(item).is_some_and(|id| exact(QUALIFIER, id)))
        .flat_map(|cluster| items(cluster, "items"))
}

/// The codes the qualifier of the problem `entry` holds, each of which stands
/// for one value of one of its elements.
fn qualifiers(entry: &Value) -> Vec<&str> {
    qualified(entry)
        .filter_map(|element| {
            element
                .pointer("/value/defining_code/code_string")?
                .as_str()
        })
        .collect()
}

/// The items of the data of `entry`.
fn details(entry: &Value) -> impl Iterator<Item = &Value> {
    entry
        .get("data")
        .into_iter()
        .flat_map(|data| items(data, "items"))
}

/// Reads what the global exclusion `entry` of `composition` states into
/// `gathered`: a statement by the code of its name (`exclusion_global.v1`
/// `at0003` to `at0007`), and one with no code read here as an entry named in
/// every section it can be about.
fn excluded(composition: &Value, entry: &Value, archetype: &str, gathered: &mut Gathered) {
    /// The code of a statement about the family's history, which no section lists.
    const FAMILY: &str = "at0004";
    for item in entry
        .pointer("/data/items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item.get("archetype_node_id").and_then(Value::as_str) == Some("at0002"))
    {
        let read = |pointer: &str| item.pointer(pointer).and_then(Value::as_str);
        let code = read("/name/defining_code/code_string").filter(|_| exact(EXCLUSION, archetype));
        let home = match code {
            Some(FAMILY) => continue,
            Some("at0003") => Some(&PROBLEMS),
            Some("at0005") => Some(&MEDICATIONS),
            Some("at0006") => Some(&PROCEDURES),
            Some("at0007") => Some(&ALLERGIES),
            _ => None,
        };
        if let (Some(home), Some(text)) = (home, read("/value/value")) {
            gathered.exclusions.push(Exclusion {
                slice: home.slice,
                text: text.to_owned(),
                origin: Origin::of(composition),
                whole: true,
            });
            continue;
        }
        gathered.unplaced.extend(
            [&PROBLEMS, &MEDICATIONS, &PROCEDURES, &ALLERGIES]
                .into_iter()
                .filter(|named| home.is_none_or(|home| home == *named))
                .map(|home| Unplaced {
                    slice: home.slice,
                    archetype: archetype.to_owned(),
                    why: Why::Unmapped,
                }),
        );
    }
}

/// The run of `entry` alone, in the section `home` of a composition of the
/// patient summary template that keeps the uid, the composer, the context, the
/// language and the audit of `composition`, so what is mapped names its source
/// and a time nobody stated stays known as one.
fn housed(composition: &Value, home: &'static Home, entry: &Value) -> Run {
    const COMPOSITION: &str = "openEHR-EHR-COMPOSITION.health_summary.v1";
    let text = |value: &str| json!({"_type": "DV_TEXT", "value": value});
    let archetyped = |id: &str| json!({"_type": "ARCHETYPED", "archetype_id": {"_type": "ARCHETYPE_ID", "value": id}, "rm_version": "1.1.0"});
    let details = json!({
        "_type": "ARCHETYPED",
        "archetype_id": {"_type": "ARCHETYPE_ID", "value": COMPOSITION},
        "template_id": {"_type": "TEMPLATE_ID", "value": PATIENT_SUMMARY_TEMPLATE},
        "rm_version": "1.1.0",
    });
    let mut whole = Map::new();
    for kept in [
        "uid",
        "language",
        "territory",
        "category",
        "composer",
        "context",
        "feeder_audit",
    ] {
        if let Some(value) = composition.get(kept) {
            whole.insert(String::from(kept), value.clone());
        }
    }
    whole.insert(String::from("_type"), json!("COMPOSITION"));
    whole.insert(String::from("name"), text("Patient summary"));
    whole.insert(String::from("archetype_node_id"), json!(COMPOSITION));
    whole.insert(String::from("archetype_details"), details);
    whole.insert(
        String::from("content"),
        json!([{
            "_type": "SECTION",
            "name": text(home.name),
            "archetype_node_id": home.section,
            "archetype_details": archetyped(home.section),
            "items": [entry],
        }]),
    );
    Run {
        origin: Origin::of(composition),
        composition: Value::Object(whole),
        entries: archetype_of(entry)
            .map(|archetype| (home, archetype.to_owned()))
            .into_iter()
            .collect(),
        own: false,
    }
}
