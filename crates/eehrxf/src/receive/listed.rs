// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a received document says of a medicine by the section it lists it in, beside the status
//! the medicine has itself (feature `openehr`).
//!
//! The two may contradict each other, and neither is taken for the truth: the answer and the
//! comment of the composition give both, so that a person asks. No specification governs this: our
//! own design.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use fhir_types::codec::Object;
use fhir_types::codec::Value;

use crate::receive::reference::Entry;
use crate::receive::reference::Target;
use crate::receive::reference::resolve_in;

/// The LOINC code of the section of treatment that ended.
// NOTE: HDR 1.0.0 composition-eu-hdr, sectionPharmacotherapy: "Drug treatment discontinued before
// discharge".
const ENDED: &str = "87232-5";

/// The status codes of a treatment that goes on or is to come.
const GOES_ON: [&str; 5] = ["active", "in-progress", "intended", "on-hold", "draft"];

/// The status codes of a treatment that is over.
const IS_OVER: [&str; 3] = ["completed", "stopped", "not-taken"];

/// A section of the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Section {
    /// Its FHIRPath, `Composition.section[3]`.
    path: String,
    /// The title its sender gave it.
    title: Option<String>,
    /// Its LOINC code.
    code: Option<String>,
    /// Whether it, or one it stands in, is the section of treatment that ended.
    is_of_the_ended: bool,
}

/// The sections that list each medicine of a document, by the place of its entry.
pub(super) type Listed = BTreeMap<usize, Vec<Section>>;

/// Returns the sections of `entries` that list each medicine, and for a `Medication` those of the
/// entries that refer to it.
pub(super) fn listed(entries: &[Entry<'_>]) -> Listed {
    let mut found = Listed::new();
    if let Some(document) = entries.first().and_then(|entry| entry.resource) {
        sections(entries, (document, "Composition"), false, &mut found);
    }
    let mut named: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for (holder, entry) in entries.iter().enumerate() {
        let medicine = entry
            .resource
            .and_then(|resource| resource.get("medicationReference")?.as_object());
        if let Some(place) = medicine.and_then(|reference| entry_of(entries, holder, reference)) {
            named.entry(place).or_default().insert(holder);
        }
    }
    for (place, holders) in named {
        let of_holders: Vec<Section> = (holders.iter())
            .filter_map(|holder| found.get(holder))
            .flatten()
            .cloned()
            .collect();
        let held = found.entry(place).or_default();
        for section in of_holders {
            if !held.contains(&section) {
                held.push(section);
            }
        }
    }
    found.retain(|place, _| is_medicine(entries.get(*place)));
    found
}

/// Whether the resource of `entry` is about a medicine.
fn is_medicine(entry: Option<&Entry<'_>>) -> bool {
    entry
        .and_then(Entry::resource_type)
        .is_some_and(|kind| kind.starts_with("Medication"))
}

/// What the section and the status of a medicine say together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
    /// Both say that the treatment is over.
    Over,
    /// The section says that it is over, and the status that it goes on.
    Contradicted(&'static str),
    /// It is a dose that was given or dispensed, whose status says nothing of the treatment.
    Dose,
    /// The status says that the treatment is over, and it is listed in another section too.
    Elsewhere(&'static str),
    /// The status says nothing of it.
    Open,
}

/// Returns what `sections` and the status of `resource` say, `None` when no section is the one of
/// treatment that ended.
fn said(sections: &[Section], resource: &Object) -> Option<Said> {
    if !sections.iter().any(|section| section.is_of_the_ended) {
        return None;
    }
    let text = |name: &str| resource.get(name).and_then(Value::as_str);
    let is_the_treatment = ["MedicationStatement", "MedicationRequest"];
    let known = |codes: &[&'static str]| {
        let status = text("status")?;
        codes.iter().copied().find(|code| *code == status)
    };
    // NOTE: R4 Medication.status is about the product.
    if text("resourceType") == Some("Medication") {
        return Some(Said::Open);
    }
    if let Some(status) = known(&GOES_ON) {
        return Some(Said::Contradicted(status));
    }
    if !text("resourceType").is_some_and(|kind| is_the_treatment.contains(&kind)) {
        return Some(Said::Dose);
    }
    Some(match known(&IS_OVER) {
        Some(_) if sections.iter().all(|section| section.is_of_the_ended) => Said::Over,
        Some(status) => Said::Elsewhere(status),
        None => Said::Open,
    })
}

/// Returns what the answer says of the medicine `resource` that `sections` list, which holds no
/// words of the sender: `None` when no section says anything of its use.
pub(super) fn to_the_sender(sections: &[Section], resource: &Object) -> Option<String> {
    let said = said(sections, resource)?;
    let places: Vec<String> = sections.iter().map(Section::place).collect();
    let places = format!("it stands in {}", places.join(" and "));
    let ask = "send a medicine the patient takes after the stay as a MedicationRequest in the \
               section of LOINC 75311-1";
    Some(match said {
        Said::Over | Said::Dose => places,
        Said::Elsewhere(status) => format!(
            "{places}, and its own status is {status}: the record does not say whether the \
             patient still takes it; {ask}"
        ),
        Said::Contradicted(status) => format!(
            "{places}, and its own status is {status}: the two contradict each other, and the \
             record does not say which one holds; {ask}"
        ),
        Said::Open => format!(
            "{places}, and its own status does not say whether the patient still takes it; {ask}"
        ),
    })
}

/// Returns what the comment of the composition says of the medicine `resource` that `sections`
/// list: `None` when no section lists it.
///
/// It holds words of the sender, so it belongs in the record alone.
pub(super) fn to_the_reader(sections: &[Section], resource: &Object) -> Option<String> {
    if sections.is_empty() {
        return None;
    }
    let places: Vec<String> = sections.iter().map(Section::words).collect();
    let places = format!("listed in {}", places.join(" and "));
    Some(match said(sections, resource) {
        None | Some(Said::Over | Said::Dose) => places,
        Some(Said::Elsewhere(status)) => {
            format!("{places}, and its own status is {status}: ask whether the patient takes it")
        }
        Some(Said::Contradicted(status)) => format!(
            "{places}, while its own status is {status}: the two contradict each other, so ask \
             whether the patient takes it"
        ),
        Some(Said::Open) => {
            format!("{places}, and its own status does not say whether the patient takes it: ask")
        }
    })
}

impl Section {
    /// Returns its path, its code and what the code is for.
    fn place(&self) -> String {
        self.with_code(self.path.clone())
    }

    /// Returns its title, or else its path, with its code and what the code is for.
    fn words(&self) -> String {
        self.with_code(self.title.as_ref().map_or_else(
            || format!("the section {}", self.path),
            |title| format!("the section \"{title}\""),
        ))
    }

    /// Returns `named` with the code of the section and what the code is for.
    fn with_code(&self, named: String) -> String {
        let ended = "for drug treatment discontinued before discharge";
        match self.code.as_deref() {
            Some(code) if code == ENDED => format!("{named} (LOINC {code}, {ended})"),
            Some(code) if self.is_of_the_ended => {
                format!("{named} (LOINC {code}, inside the one {ended})")
            }
            Some(code) => format!("{named} (LOINC {code})"),
            None if self.is_of_the_ended => format!("{named} (inside the one {ended})"),
            None => named,
        }
    }
}

/// Adds to `found` the sections of `holder`, a document or a section of it at `path`, by each
/// entry they list. `inside` says whether it stands in the section of treatment that ended.
fn sections(
    entries: &[Entry<'_>],
    (holder, path): (&Object, &str),
    inside: bool,
    found: &mut Listed,
) {
    let list = |held: &Object, name: &str| {
        let list = held.get(name).and_then(Value::as_array);
        list.unwrap_or_default().to_vec()
    };
    for (at, section) in list(holder, "section").iter().enumerate() {
        let Some(held) = section.as_object() else {
            continue;
        };
        let code = loinc(held);
        let one = Section {
            path: format!("{path}.section[{at}]"),
            title: held.get("title").and_then(Value::as_str).map(str::to_owned),
            is_of_the_ended: inside || code.as_deref() == Some(ENDED),
            code,
        };
        for reference in list(held, "entry").iter().filter_map(Value::as_object) {
            if let Some(place) = entry_of(entries, 0, reference) {
                found.entry(place).or_default().push(one.clone());
            }
        }
        sections(entries, (held, &one.path), one.is_of_the_ended, found);
    }
}

/// Returns the place of the entry that `reference`, held by the entry at `holder`, names.
fn entry_of(entries: &[Entry<'_>], holder: usize, reference: &Object) -> Option<usize> {
    // NOTE: a reference that names no single entry of the document lists none of its medicines.
    match resolve_in(entries, holder, reference) {
        Ok(Target::Entry(place)) => Some(place),
        _ => None,
    }
}

/// Returns the LOINC code of `section`.
fn loinc(section: &Object) -> Option<String> {
    let codings = section.get("code")?.get("coding")?.as_array()?;
    let text = |coding: &Value, name: &str| coding.get(name)?.as_str().map(str::to_owned);
    (codings.iter())
        .find(|coding| text(coding, "system").as_deref() == Some("http://loinc.org"))
        .and_then(|coding| text(coding, "code"))
}
