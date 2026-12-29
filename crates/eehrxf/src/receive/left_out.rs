// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A received document with a resource the composition would hold under
//! another meaning (feature `openehr`).
//!
//! `$toopenehr` refuses such a resource
//! ([`fhirconnect::engine::kept::turned`]). A document holds many resources,
//! and one cancelled prescription or refuted diagnosis must not keep the
//! others out of the record, so its entry is left out and the original content
//! keeps it. The outcome names its place and its element, and never a value.
//! The comment of the composition, where the template has one, names what was
//! left out to the clinician who reads the record (`LeftOut::told`). The
//! document is refused when it is the resource the composition is made of, or
//! one no single entry holds. No specification governs either rule: our own
//! design.

use std::collections::BTreeMap;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::bundle::Bundle;
use fhir_types::r4::composition::CompositionSection;
use fhir_types::r4::observation::Observation;
use fhir_types::r4::operation_outcome::OperationOutcomeIssue;
use fhir_types::r4::primitives;
use fhir_types::r4::reference::Reference;
use fhir_types::r4::resource::Resource;
use fhirconnect::engine::medicine;
use fhirconnect::operations::error::OperationError;
use fhirconnect::operations::issues::WARNING;
use fhirconnect::operations::issues::issue;

use crate::receive::accounted::is_treatment;
use crate::receive::reference::Entry;
use crate::receive::reference::Target;
use crate::receive::reference::resolve_in;
use crate::receive::telling::Original;

/// The `IssueType` code of an element the composition does not carry
/// (<https://hl7.org/fhir/R4/valueset-issue-type.html>).
const INCOMPLETE: &str = "incomplete";

/// The element that lists the results of a panel.
const MEMBERS: &str = "Observation.hasMember";

/// The element that names the medicine of an order.
const MEDICINE: &str = "MedicationRequest.medication";

/// An entry of a received Bundle that was left out of the composition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LeftOut {
    /// Its place in the Bundle as it was received.
    place: usize,
    /// Each element it was left out for, its path starting at the type of the
    /// resource.
    elements: Vec<String>,
}

impl LeftOut {
    /// Returns the FHIRPath of its place, `Bundle.entry[7]`.
    pub(super) fn at(&self) -> String {
        format!("Bundle.entry[{}]", self.place)
    }

    /// Returns the issue that names it, the element and never its value.
    ///
    /// `commented` says whether the composition has a comment that names it to
    /// the reader of the record; the sender is told when it has none.
    pub(super) fn issue(&self, commented: bool, original: Original) -> OperationOutcomeIssue {
        let seen = if commented {
            "the comment of the composition names it to the reader"
        } else {
            "the reader of the record is not told, since its template has no comment"
        };
        let elements = (self.elements.iter())
            .map(|element| format!("`{element}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let why = if self.elements.iter().any(|element| element == MEDICINE) {
            format!(
                "for its {elements}: an order is stored under the name of its medicine, and none \
                 was found; send the name in `Medication.code`, `medicationCodeableConcept` or \
                 `medicationReference.display`"
            )
        } else {
            format!("which has no place for its {elements} and would say something else without it")
        };
        let mut declared = issue(
            WARNING,
            INCOMPLETE,
            &format!(
                "the resource is left out of the composition, {why}; {}, and {seen}",
                original.words()
            ),
        );
        declared.expression = vec![primitives::String::from(self.at())];
        declared
    }

    /// Whether the entry, one of `entries`, is an allergy, a medicine or an implant.
    pub(super) fn is_treatment(&self, entries: &[Entry<'_>]) -> bool {
        (entries.get(self.place).and_then(Entry::resource_type))
            .is_some_and(|kind| is_treatment(kind) && kind != "Device")
    }

    /// Returns what the comment of the composition tells its reader:
    /// `left out whole for its MedicationRequest.doNotPerform [Bundle.entry[7]]`.
    pub(super) fn words(&self) -> String {
        format!(
            "left out whole for its {} [{}]",
            self.elements.join(", "),
            self.at()
        )
    }

    /// Returns what a clinician reads of it, `entries` the ones of the document
    /// as it was received: `Not in the list: Methotrexate, status stopped,
    /// reason: Rash`.
    ///
    /// It holds clinical values, so it belongs in the record alone.
    pub(super) fn told(&self, entries: &[Entry<'_>]) -> String {
        let Some(resource) = entries.get(self.place).and_then(|entry| entry.resource) else {
            return format!("Not in the list: {}", self.words());
        };
        let name = name(resource, entries, self.place, concept);
        let is_named = name.is_some();
        let name = name.unwrap_or_else(|| unnamed(resource));
        let mut said = vec![format!("Not in the list: {name}")];
        for element in &self.elements {
            let state = if element != MEDICINE {
                state(element, resource)
            } else if is_named {
                String::from("its medicine has no name the record can take")
            } else if let Some(status) = resource.get("status").and_then(Value::as_str) {
                format!("status {status}")
            } else {
                continue;
            };
            if !said.contains(&state) {
                said.push(state);
            }
        }
        let forbidden = resource.get("doNotPerform") == Some(&Value::Bool(true));
        let reasons: Vec<String> = [("statusReason", true), ("reasonCode", forbidden)]
            .into_iter()
            .filter(|&(_, counts)| counts)
            .filter_map(|(member, _)| resource.get(member))
            .flat_map(|held| held.as_array().unwrap_or(core::slice::from_ref(held)))
            .filter_map(concept)
            .collect();
        if !reasons.is_empty() {
            said.push(format!("reason: {}", reasons.join(", ")));
        }
        said.join(", ")
    }
}

/// A received Bundle and what was left out of it.
#[derive(Debug)]
pub(super) struct Standing {
    /// The entries that are left.
    bundle: Bundle,
    /// The place each of them was received at.
    places: Vec<usize>,
    /// The entries that were left out, by their place.
    left_out: BTreeMap<usize, LeftOut>,
}

impl Standing {
    /// Returns the whole of `bundle`.
    pub(super) fn new(bundle: &Bundle) -> Self {
        Self {
            places: (0..bundle.entry.len()).collect(),
            bundle: bundle.clone(),
            left_out: BTreeMap::new(),
        }
    }

    /// Returns the entries that are left.
    pub(super) const fn bundle(&self) -> &Bundle {
        &self.bundle
    }

    /// Returns each entry that was left out, in the order they were received.
    pub(super) fn into_left_out(self) -> Vec<LeftOut> {
        self.left_out.into_values().collect()
    }

    /// Leaves out each entry `refused` names, so the rest can be run again.
    ///
    /// # Errors
    ///
    /// Returns `refused` when it is about anything else, about the resource the
    /// composition is made of, or about one that is in no entry of its own.
    pub(super) fn leave_out(&mut self, refused: OperationError) -> Result<(), OperationError> {
        let OperationError::Turned { ref turned, .. } = refused else {
            return Err(refused);
        };
        let mut found: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for one in turned {
            let Some(at) = one.entry() else {
                return Err(refused);
            };
            found.entry(at).or_default().push(one.path().to_owned());
        }
        if found.is_empty() {
            return Err(refused);
        }
        let mut emptied = Vec::new();
        for (at, elements) in found.into_iter().rev() {
            emptied.extend(self.take_out(at, elements));
        }
        while let Some(place) = emptied.pop() {
            if let Some(at) = self.places.iter().position(|&held| held == place) {
                emptied.extend(self.take_out(at, vec![String::from(MEMBERS)]));
            }
        }
        Ok(())
    }

    /// Leaves out the entry at `at` for `elements`, and returns the place of each
    /// panel that says nothing without it.
    fn take_out(&mut self, at: usize, elements: Vec<String>) -> Vec<usize> {
        let emptied = self.unlist(at);
        self.bundle.entry.remove(at);
        let place = self.places.remove(at);
        self.left_out.insert(place, LeftOut { place, elements });
        emptied
    }

    /// Takes the entry at `at` out of the sections, the reports and the panels that
    /// list it, out of the reports it is the specimen of and the document it is the stay
    /// of, and returns the place of each panel it was the last member of.
    ///
    /// Any other reference to it stays, so a resource that needs it is not
    /// stored as if it had never named it.
    fn unlist(&mut self, at: usize) -> Vec<usize> {
        let mut emptied = Vec::new();
        let Some(url) = self
            .bundle
            .entry
            .get(at)
            .and_then(|entry| entry.full_url.as_ref())
            .and_then(|url| url.value.clone())
        else {
            return emptied;
        };
        for (entry, &place) in self.bundle.entry.iter_mut().zip(&self.places) {
            if let Some(Resource::Composition(composition)) = entry.resource.as_mut() {
                for section in &mut composition.section {
                    unlisted(section, &url);
                }
                composition.encounter.take_if(|stay| names(stay, &url));
            }
            match entry.resource {
                Some(Resource::DiagnosticReport(ref mut report)) => {
                    report.result.retain(|result| !names(result, &url));
                    report.specimen.retain(|specimen| !names(specimen, &url));
                }
                Some(Resource::Observation(ref mut panel)) => {
                    let listed = !panel.has_member.is_empty();
                    panel.has_member.retain(|member| !names(member, &url));
                    if listed && panel.has_member.is_empty() && !says_something(panel) {
                        emptied.push(place);
                    }
                }
                _ => {}
            }
        }
        emptied
    }
}

/// Returns what is said of `resource`, which its sender gave no name: of an order the directions,
/// which often tell a doctor which medicine it was.
fn unnamed(resource: &Object) -> String {
    let said = match resource.get("resourceType").and_then(Value::as_str) {
        Some("MedicationRequest") => {
            let steps = resource.get("dosageInstruction").and_then(Value::as_array);
            let directions: Vec<&str> = (steps.unwrap_or_default().iter())
                .filter_map(|step| step.get("text")?.as_str())
                .collect();
            let order = "an order for a medicine without a name";
            if directions.is_empty() {
                return String::from(order);
            }
            return format!("{order}: {}", directions.join("; "));
        }
        Some("Encounter") => "a visit or stay",
        Some("CarePlan") => "a care plan the sender gave no name",
        Some("Specimen") => "a specimen the sender gave no name",
        _ => "an entry the sender gave no name",
    };
    String::from(said)
}

/// Returns the name of what `resource`, the one of the entry at `holder`, is
/// about: a medicine, a vaccine, a diagnosis, a request, a specimen, a plan, a device, a person or
/// a place.
pub(super) fn name(
    resource: &Object,
    entries: &[Entry<'_>],
    holder: usize,
    worded: fn(&Value) -> Option<String>,
) -> Option<String> {
    if resource.get("resourceType").and_then(Value::as_str) == Some("FamilyMemberHistory") {
        return of_a_relative(resource, worded);
    }
    let own = ["medicationCodeableConcept", "vaccineCode", "code"]
        .into_iter()
        .find_map(|member| worded(resource.get(member)?))
        .or_else(|| Some(resource.get("title")?.as_str()?.to_owned()))
        .or_else(|| {
            let named = resource.get("deviceName")?.as_array()?.first()?;
            Some(named.get("name")?.as_str()?.to_owned())
        })
        .or_else(|| {
            let held = resource.get("name")?;
            let whole = held.as_str().map(str::to_owned);
            whole.or_else(|| person(held.as_array()?.first()?))
        })
        .or_else(|| {
            let kind = resource.get("resourceType").and_then(Value::as_str);
            (kind == Some("Medication"))
                .then(|| medicine::named(&Value::Object(resource.clone()), None))?
        })
        // The kind of a hospital or a ward says less than its name.
        .or_else(|| {
            let kind = resource.get("type")?;
            worded(kind).or_else(|| worded(kind.as_array()?.first()?))
        });
    own.or_else(|| {
        let reference = resource.get("medicationReference")?;
        // NOTE: a reference that resolves to no entry is no error here: its own label is the name.
        let target = resolve_in(entries, holder, reference.as_object()?).ok();
        let label = reference.as_object().and_then(medicine::label_of);
        let medicine = match target {
            Some(Target::Entry(at)) => Some(Value::Object(entries.get(at)?.resource?.clone())),
            Some(Target::Contained { ref id, .. }) => resource
                .get("contained")
                .and_then(Value::as_array)?
                .iter()
                .find(|held| held.get("id").and_then(Value::as_str) == Some(id))
                .cloned(),
            None => None,
        };
        let Some(medicine) = medicine else {
            return label.map(str::to_owned);
        };
        (medicine.get("code").and_then(worded)).or_else(|| medicine::named(&medicine, label))
    })
}

/// Returns who of the family `resource` is about and each illness it states.
fn of_a_relative(resource: &Object, worded: fn(&Value) -> Option<String>) -> Option<String> {
    let relative = resource.get("relationship").and_then(worded);
    let illnesses = resource.get("condition").and_then(Value::as_array);
    let said: Vec<String> = (relative.into_iter())
        .chain((illnesses.unwrap_or_default().iter()).filter_map(|one| worded(one.get("code")?)))
        .collect();
    (!said.is_empty()).then(|| said.join(", "))
}

/// Returns the text of a `HumanName`, or else its parts.
fn person(held: &Value) -> Option<String> {
    if let Some(text) = held.get("text").and_then(Value::as_str) {
        return Some(text.to_owned());
    }
    let list = |member: &str| {
        let parts = held.get(member).and_then(Value::as_array);
        parts.unwrap_or_default().iter().filter_map(Value::as_str)
    };
    let family = held.get("family").and_then(Value::as_str);
    let parts: Vec<&str> = (list("prefix").chain(list("given")))
        .chain(family)
        .chain(list("suffix"))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// Returns what the element at `path` of `resource` says of it: `status
/// stopped`, `not to be given`, `refuted`.
fn state(path: &str, resource: &Object) -> String {
    let member = path.split_once('.').map_or(path, |(_, member)| member);
    let value = resource.get(member);
    let is_report =
        resource.get("resourceType").and_then(Value::as_str) == Some("DiagnosticReport");
    match (member, value) {
        ("status", _) if path == "DiagnosticReport.status" && !is_report => {
            String::from("its report was taken back")
        }
        ("effective", _) => String::from("of another time than its report"),
        ("note", Some(_)) => String::from("with a note the record has no place for"),
        ("note", None) => String::from("another result of its code has a note, and it has none"),
        ("doNotPerform", Some(_)) => {
            let medicine = path.starts_with("Medication");
            String::from(if medicine {
                "not to be given"
            } else {
                "not to be done"
            })
        }
        ("hasMember", _) => String::from("none of its results is in the list"),
        ("doNotPerform", None) => {
            String::from("the sender says in an extension whether it is to be given")
        }
        ("status" | "intent", Some(code)) => {
            format!("{member} {}", code.as_str().unwrap_or_default())
        }
        (_, Some(held)) => concept(held).unwrap_or_else(|| format!("{member} not stated")),
        (_, None) => String::from("with an extension that changes its meaning"),
    }
}

/// Returns the text of a `CodeableConcept`, or else the display or the code of
/// each of its codings, `None` when it holds none.
pub(super) fn concept(held: &Value) -> Option<String> {
    if let Some(text) = held.get("text").and_then(Value::as_str) {
        return Some(text.to_owned());
    }
    let codings: Vec<&str> = held
        .get("coding")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(|coding| {
            coding
                .get("display")
                .or_else(|| coding.get("code"))?
                .as_str()
        })
        .collect();
    (!codings.is_empty()).then(|| codings.join(", "))
}

/// Returns the words of a `CodeableConcept` with each of its codes and their system, and says so
/// when it has a code alone.
pub(super) fn with_code(held: &Value) -> Option<String> {
    let codings = held.get("coding").and_then(Value::as_array);
    let text = |coding: &Value, name: &str| coding.get(name)?.as_str().map(str::to_owned);
    let codings = codings.unwrap_or_default();
    let codes: Vec<String> = (codings.iter())
        .filter_map(|coding| {
            let code = text(coding, "code")?;
            let system = text(coding, "system").map_or_else(
                || String::from("no system"),
                |system| match system.as_str() {
                    "http://snomed.info/sct" => String::from("SNOMED CT"),
                    "http://loinc.org" => String::from("LOINC"),
                    _ => system,
                },
            );
            Some(format!("{system} {code}"))
        })
        .collect();
    let words =
        text(held, "text").or_else(|| codings.iter().find_map(|coding| text(coding, "display")));
    match (words, codes.is_empty()) {
        (Some(words), true) => Some(words),
        (Some(words), false) => Some(format!("{words} ({})", codes.join(", "))),
        (None, false) => Some(format!("the code {}, no name given", codes.join(", "))),
        (None, true) => None,
    }
}

/// Whether `panel` states a result of its own, or why it has none.
fn says_something(panel: &Observation) -> bool {
    panel.value.is_some() || panel.data_absent_reason.is_some() || !panel.component.is_empty()
}

/// Takes the references to the entry `url` out of `section` and the sections in
/// it.
fn unlisted(section: &mut CompositionSection, url: &str) {
    section.entry.retain(|entry| !names(entry, url));
    for inner in &mut section.section {
        unlisted(inner, url);
    }
}

/// Whether `reference` names the entry `url`, whole or by its type and id.
fn names(reference: &Reference, url: &str) -> bool {
    reference
        .reference
        .as_ref()
        .and_then(|literal| literal.value.as_deref())
        .is_some_and(|literal| url == literal || url.ends_with(&format!("/{literal}")))
}
