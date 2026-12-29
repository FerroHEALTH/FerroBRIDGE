// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where a shipped mapping lets a FHIR list end in one openEHR value.
//!
//! FHIRconnect maps the last entry of such a list
//! (`recurrence/TransformingList.adoc`), so a second dose, note or flag would
//! go. The facade refuses a write that loses one, and this list names each
//! place where that can happen, so no new one comes in unseen (no
//! specification governs it: our own design).

use std::collections::BTreeSet;
use std::error::Error;
use std::path::Path;

use ferrobridge_server::mappings;
use ferrobridge_server::mappings::Selection;
use ferrobridge_server::mappings::shipped::Shipped;
use ferrobridge_server::mappings::tree::Tree;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::traverse::functions::MappingFunctions as _;
use fhirconnect::model::ast::keyword::DataType;
use fhirconnect::model::ast::keyword::Direction;
use fhirconnect::model::semantic::MappingCodeRegistry as _;
use fhirconnect::operations::programs::ProgramSet;
use fhirconnect::resolve::program::Program;
use fhirconnect::resolve::program::mapping::Derived;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::mapping::Method;
use fhirconnect::resolve::program::target::FhirTarget;
use fhirconnect::resolve::program::target::OpenehrTarget;
use fhirconnect::tree::element::Move;
use openehr_mapping_core::index::paths::FlatId;

/// The mapping set of a site, which the load asks for beside the shipped ones.
const SITE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/fixtures");

/// Returns the lists `target` steps through, as the path up to each.
fn lists(target: &FhirTarget) -> Vec<String> {
    let mut walked = format!("{}{}", target.level(), target.resolved().resource());
    let mut found = Vec::new();
    for step in target.resolved().moves() {
        match step {
            Move::Member(field) => {
                walked = format!("{walked}.{}", field.key());
                if field.repeats() {
                    found.push(walked.clone());
                }
            }
            Move::Choice { field, .. } => walked = format!("{walked}.{}", field.key()),
            // One url names one entry, so an extension is no list here.
            Move::Extension { url, .. } => walked = format!("{walked}.extension({url})"),
            Move::Ordinal(_) | Move::Index(_) => {
                found.pop();
            }
            Move::Predicate(_) | Move::Resolve { .. } => {}
        }
    }
    found
}

/// What the mappings above one mapping bound.
#[derive(Clone, Default)]
struct Bound {
    /// The FHIR lists they took entries of.
    lists: BTreeSet<String>,
    /// How many openEHR lists and repeating nodes they wrote entries of.
    axes: usize,
    /// The list whose entries have no place of their own yet.
    waiting: Option<String>,
}

impl Bound {
    /// Returns what is bound below a mapping of `fhir` to `openehr`.
    fn below(&self, fhir: Option<&FhirTarget>, openehr: Option<&OpenehrTarget>) -> Self {
        let mut next = self.clone();
        let mut entered = None;
        for list in fhir.map_or_default(lists) {
            if next.lists.insert(list.clone()) {
                entered = Some(list);
            }
        }
        let axes = openehr.map_or(0, |target| {
            target.occurrences().len() + target.lists().len()
        });
        if axes > next.axes {
            next.axes = axes;
            next.waiting = None;
        } else if entered.is_some() {
            next.waiting = entered;
        }
        next
    }
}

/// Collects each place where `mappings`, below what `bound` holds, let a list
/// end in one value.
fn narrows(context: &str, mappings: &[Mapping], bound: &Bound, found: &mut BTreeSet<String>) {
    for mapping in mappings {
        let inward = mapping
            .direction()
            .is_none_or(|only| only == Direction::FhirToOpenehr);
        if !inward {
            continue;
        }
        let mut next = bound.below(mapping.fhir(), mapping.openehr());
        // One entry is taken by what it says, and the others are left out by name.
        if let Method::Programmed { code, .. } = mapping.method()
            && Library.chooses(code)
        {
            next.waiting = None;
        }
        let writes = match mapping.method() {
            Method::Value => {
                !mapping.manual().is_empty()
                    || (mapping.data_type() != Some(DataType::None)
                        && !matches!(mapping.derived(), Some(Derived::Anchor))
                        && mapping.fhir().is_some())
            }
            Method::Programmed { code, .. } => !Library.takes_whole_list(code),
            Method::Slot { mappings, .. }
            | Method::SlotContext { mappings, .. }
            | Method::Reference { mappings, .. } => {
                narrows(context, mappings, &next, found);
                false
            }
            Method::Link { .. } | Method::Participation { .. } => false,
        };
        if writes && let (Some(list), Some(target)) = (next.waiting.as_ref(), mapping.openehr()) {
            let chosen = if mapping.fhir_condition().is_some() {
                " (one is chosen by a condition)"
            } else {
                ""
            };
            found.insert(format!(
                "{context}: {} takes {} into {}{}{chosen}",
                mapping.name(),
                list.trim_start_matches(|digit: char| digit.is_ascii_digit()),
                target.node().aql_path().as_str(),
                if target.tail().segments.is_empty() {
                    String::new()
                } else {
                    format!("/{}", target.tail())
                },
            ));
        }
        narrows(context, mapping.followed_by(), &next, found);
    }
}

/// Whether a node below the repeating nodes `own` can occur several times where
/// the mapping above holds an instance of each of `bound`, and the run one of each
/// of `pinned`.
///
/// It is the engine's own reading: only the nodes the two paths share keep their
/// instance, so a node beside the one a split pins is free.
fn is_free(own: &[FlatId], bound: &[FlatId], pinned: &[FlatId]) -> bool {
    let shared = own.iter().zip(bound).take_while(|(a, b)| a == b).count();
    own.iter().skip(shared).any(|axis| !pinned.contains(axis))
}

/// Collects each place where `mappings`, below an instance of each of the
/// repeating nodes `bound` and in a run that pins those of `pinned`, give several
/// openEHR nodes to one resource.
fn crowds(
    context: &str,
    mappings: &[Mapping],
    (bound, pinned): (&[FlatId], &[FlatId]),
    found: &mut BTreeSet<String>,
) {
    for mapping in mappings {
        if mapping.direction() == Some(Direction::FhirToOpenehr) {
            continue;
        }
        let mut below = bound;
        if let Some(target) = mapping.openehr() {
            below = target.occurrences();
            let whole = mapping
                .fhir()
                .is_some_and(|fhir| fhir.resolved().moves().is_empty());
            if whole && is_free(below, bound, pinned) {
                found.insert(format!(
                    "{context}: {} gives several {} to one resource",
                    mapping.name(),
                    target.node().aql_path().as_str()
                ));
            }
        }
        crowds(context, mapping.followed_by(), (below, pinned), found);
        // A slot that climbs keeps the instance it came from below the node it climbs to.
        let mut held = pinned.to_vec();
        if let Some(target) = mapping.openehr() {
            let within = format!("{}/", target.node().flat_id().as_str());
            let lower = bound
                .iter()
                .filter(|axis| axis.as_str().starts_with(&within));
            held.extend(lower.cloned());
        }
        if let Method::Slot { mappings, .. }
        | Method::SlotContext { mappings, .. }
        | Method::Reference { mappings, .. } = mapping.method()
        {
            crowds(context, mappings, (below, &held), found);
        }
    }
}

/// Returns each place where `program` gives several openEHR nodes to one resource.
pub(crate) fn crowded(program: &Program) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for root in program.roots() {
        // A split at the start gives each instance of its node a resource.
        let pinned = root
            .hierarchy(program.start())
            .filter(|hierarchy| hierarchy.split_fhir().is_some())
            .and_then(|hierarchy| hierarchy.openehr())
            .map_or(root.axes(), OpenehrTarget::occurrences);
        crowds(
            program.context().as_str(),
            root.mappings(),
            (&[], pinned),
            &mut found,
        );
    }
    found
}

#[tokio::test]
async fn no_shipped_set_gives_several_nodes_to_one_resource() -> Result<(), Box<dyn Error>> {
    let mut found = BTreeSet::new();
    for apart in ["annex-x", "laboratory"] {
        for program in shipped_but(apart).await?.programs() {
            found.extend(crowded(program));
        }
    }
    let known: BTreeSet<String> = CROWDED.iter().map(ToString::to_string).collect();
    assert_eq!(known, found);
    Ok(())
}

/// Loads every shipped set but `apart`, each program with its template.
///
/// `annex-x` and `laboratory` both map the laboratory profiles of HL7 Europe,
/// so a server runs one of the two. `annex-x` holds the mapping of `hl7v2-allergy`
/// itself, so a server runs one of these two as well.
pub(crate) async fn shipped_but(apart: &str) -> Result<ProgramSet, Box<dyn Error>> {
    let beside = |set: &Shipped| apart == "annex-x" || set.name() != "hl7v2-allergy";
    let sets: Vec<Shipped> = Shipped::all()
        .filter(|set| set.name() != apart && beside(set))
        .collect();
    let templates = tempfile::tempdir()?;
    std::fs::write(
        templates.path().join("diagnose.opt"),
        ferrobridge_testkit::fixtures::DIAGNOSE_OPT,
    )?;
    let own = Tree::read(ferrobridge_server::walk::mapping_files(Path::new(SITE))?)?;
    Ok(mappings::load_selection(Selection {
        own: Some((Path::new(SITE), &own)),
        shipped: &sets,
        templates: Some(templates.path()),
        cdr: None,
    })
    .await?)
}

#[tokio::test]
async fn no_new_list_of_a_shipped_set_ends_in_one_value() -> Result<(), Box<dyn Error>> {
    let mut found = BTreeSet::new();
    for apart in ["annex-x", "laboratory"] {
        let programs = shipped_but(apart).await?;
        for program in programs.programs() {
            let root = program.inbound_root();
            let bound = Bound {
                axes: root.axes().len(),
                ..Bound::default()
            };
            narrows(
                program.context().as_str(),
                root.mappings(),
                &bound,
                &mut found,
            );
        }
    }
    for line in &found {
        println!("NARROW {line}");
    }
    let known: BTreeSet<String> = KNOWN.iter().map(ToString::to_string).collect();
    assert_eq!(known, found);
    Ok(())
}

/// Each place a shipped set gives several openEHR nodes to one resource, which
/// a composition that holds several cannot be read by: the engine refuses it
/// (`EngineError::SeveralForResource`) and never puts two into one.
///
/// No medicine is among them: each activity of an order is a resource of its
/// own (#3210).
const CROWDED: &[&str] = &[
    // A report or a measurement of several events, and nothing says which one the resource is.
    "ferrobridge_ecg_report.context: eventParent gives several /content[openEHR-EHR-OBSERVATION.ecg_result.v1]/data[at0001]/events[at0002] to one resource",
    "ferrobridge_ehds_diagnostic_report.context: eventParent gives several /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002] to one resource",
    "ferrobridge_eu_imaging.context: eventParent gives several /content[openEHR-EHR-OBSERVATION.imaging_exam_result.v1]/data[at0001]/events[at0002] to one resource",
    "ferrobridge_eu_lab_composition.context: eventParent gives several /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002] to one resource",
    "ferrobridge_eu_laboratory.context: eventParent gives several /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002] to one resource",
    "ferrobridge_hl7v2_laboratory.context: event gives several /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002] to one resource",
    "ferrobridge_spirometry_report.context: eventParent gives several /content[openEHR-EHR-OBSERVATION.spirometry_result.v2]/data[at0001]/events[at0002] to one resource",
    // The analytes of a panel, of which the engine marks one at most as the result the panel is about.
    "ferrobridge_ehds_diagnostic_report.context: panelsOut.panelReference.groupResult gives several /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt'] to one resource",
    "ferrobridge_eu_lab_composition.context: panelsOut.panelReference.groupResult gives several /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt'] to one resource",
    "ferrobridge_eu_laboratory.context: panelsOut.panelReference.groupResult gives several /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt'] to one resource",
    "ferrobridge_hl7v2_laboratory.context: panelsOut.panelReference.groupResult gives several /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1] to one resource",
    // A node its template lets repeat and a sender gives once: a status, the numbers of an order,
    // the place of a vaccination.
    "ferrobridge_eu_imaging.context: eventParent.status gives several /content[openEHR-EHR-OBSERVATION.imaging_exam_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[at0072]/value to one resource",
    "ferrobridge_hl7v2_document.context: notSigned gives several /context/other_context[at0001]/items[at0005]/value to one resource",
    "ferrobridge_hl7v2_document.context: signed gives several /context/other_context[at0001]/items[at0005]/value to one resource",
    "ferrobridge_hl7v2_laboratory.context: event.status gives several /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[at0073]/value to one resource",
    "ferrobridge_hl7v2_laboratory.context: orderNumbers gives several /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/protocol[at0004]/items[at0094] to one resource",
    "ferrobridge_hl7v2_laboratory.context: status gives several /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0005]/value to one resource",
    "ferrobridge_hl7v2_laboratory_result.context: status gives several /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0005]/value to one resource",
    "ferrobridge_hl7v2_vaccination.context: place.organisation gives several /content[openEHR-EHR-ACTION.medication.v1]/protocol[at0030]/items[openEHR-EHR-CLUSTER.organisation.v1] to one resource",
];

/// Each place a shipped set lets a list end in one value, and what becomes of a
/// second one there.
const KNOWN: &[&str] = &[
    // An extension of one url: a condition takes that one, and any other is named as left out.
    "ferrobridge_eu_mpd_request.context: order.overallDirections takes MedicationRequest.extension into /content[openEHR-EHR-INSTRUCTION.medication_order.v3]/activities[at0001]/description[at0002]/items[at0009]/value (one is chosen by a condition)",
    "ferrobridge_eu_mpd_request.context: order.overallDirections.overallDirectionsValue takes MedicationRequest.extension into /content[openEHR-EHR-INSTRUCTION.medication_order.v3]/activities[at0001]/description[at0002]/items[at0009]/value",
    // A code of one named system: a condition takes that coding, and one of another system writes
    // nothing.
    "ferrobridge_ehds_allergy_intolerance.context: activeInactive.activeInactiveAllergies takes AllergyIntolerance.clinicalStatus.coding into /content[openEHR-EHR-SECTION.adhoc.v1,'Allergies and intolerances']/items[openEHR-EHR-EVALUATION.adverse_reaction_risk.v2]/data[at0001]/items[at0130]/value",
    "ferrobridge_ehds_allergy_intolerance.context: verificationStatus.verificationStatusAllergies takes AllergyIntolerance.verificationStatus.coding into /content[openEHR-EHR-SECTION.adhoc.v1,'Allergies and intolerances']/items[openEHR-EHR-EVALUATION.adverse_reaction_risk.v2]/data[at0001]/items[at0063]/value",
    "ferrobridge_ehds_condition.context: activeInactive takes Condition.clinicalStatus.coding into /content[openEHR-EHR-SECTION.adhoc.v1,'Problem list']/items[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0003]/value",
    "ferrobridge_ehds_condition.context: confirmed takes Condition.verificationStatus.coding into /content[openEHR-EHR-SECTION.adhoc.v1,'Problem list']/items[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[at0073]/value",
    "ferrobridge_ehds_condition.context: diagnosticStatus takes Condition.verificationStatus.coding into /content[openEHR-EHR-SECTION.adhoc.v1,'Problem list']/items[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0004]/value",
    "ferrobridge_ehds_condition.context: occurrence takes Condition.clinicalStatus.coding into /content[openEHR-EHR-SECTION.adhoc.v1,'Problem list']/items[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0071]/value",
    "ferrobridge_ehds_condition.context: remissionStatus takes Condition.clinicalStatus.coding into /content[openEHR-EHR-SECTION.adhoc.v1,'Problem list']/items[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0089]/value",
    "ferrobridge_ehds_condition.context: resolutionPhase takes Condition.clinicalStatus.coding into /content[openEHR-EHR-SECTION.adhoc.v1,'Problem list']/items[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0083]/value",
    "ferrobridge_eu_hdr.context: activeInactive takes Condition.clinicalStatus.coding into /content[openEHR-EHR-SECTION.adhoc.v1,'Diagnostic summary']/items[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0003]/value",
    "ferrobridge_eu_hdr.context: occurrence takes Condition.clinicalStatus.coding into /content[openEHR-EHR-SECTION.adhoc.v1,'Diagnostic summary']/items[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0071]/value",
    "ferrobridge_eu_hdr.context: remissionStatus takes Condition.clinicalStatus.coding into /content[openEHR-EHR-SECTION.adhoc.v1,'Diagnostic summary']/items[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0089]/value",
    "ferrobridge_eu_hdr.context: resolutionPhase takes Condition.clinicalStatus.coding into /content[openEHR-EHR-SECTION.adhoc.v1,'Diagnostic summary']/items[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0083]/value",
    "ferrobridge_ehds_diagnostic_report.context: analyteMeasurement.quantityRanges.normalStatus.known.code takes Observation.interpretation.coding into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/normal_status/code_string",
    "ferrobridge_ehds_diagnostic_report.context: analyteMeasurement.quantityRanges.normalStatus.known.codeSet takes Observation.interpretation.coding into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']",
    "ferrobridge_ehds_laboratory_observation.context: analyteMeasurement.quantityRanges.normalStatus.known.code takes Observation.interpretation.coding into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/normal_status/code_string",
    "ferrobridge_ehds_laboratory_observation.context: analyteMeasurement.quantityRanges.normalStatus.known.codeSet takes Observation.interpretation.coding into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']",
    "ferrobridge_ehds_pregnancy_status.context: value takes Observation.valueCodeableConcept.coding into /content[openEHR-EHR-OBSERVATION.pregnancy_assertion.v0]/data[at0001]/events[at0016]/data[at0003]/items[at0004]/value",
    "ferrobridge_ehds_service_request.context: category takes ServiceRequest.category.coding into /content[openEHR-EHR-INSTRUCTION.service_request.v1,'Laborleistung']/activities[at0001]/description[at0009]/items[at0148,'Art der Laborleistung (Kategorie)']/value",
    "ferrobridge_eu_lab_composition.context: analyteMeasurement.quantityRanges.normalStatus.known.code takes Observation.interpretation.coding into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/normal_status/code_string",
    "ferrobridge_eu_lab_composition.context: analyteMeasurement.quantityRanges.normalStatus.known.codeSet takes Observation.interpretation.coding into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']",
    "ferrobridge_eu_laboratory.context: analyteMeasurement.quantityRanges.normalStatus.known.code takes Observation.interpretation.coding into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/normal_status/code_string",
    "ferrobridge_eu_laboratory.context: analyteMeasurement.quantityRanges.normalStatus.known.codeSet takes Observation.interpretation.coding into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']",
    "ferrobridge_hl7v2_laboratory.context: value.quantityRange.normalStatus.known.code takes Observation.interpretation.coding into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0001,'Analyte result']/value/normal_status/code_string",
    "ferrobridge_hl7v2_laboratory.context: value.quantityRange.normalStatus.known.codeSet takes Observation.interpretation.coding into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0001,'Analyte result']",
    // The codings of the one reason why a value is missing, of which a null flavour holds one.
    "ferrobridge_hl7v2_laboratory.context: absent.code takes Observation.dataAbsentReason.coding into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0001,'Analyte result']/null_flavour",
    "ferrobridge_hl7v2_laboratory.context: furtherValue.furtherAbsent.code takes Observation.component.dataAbsentReason.coding into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0001,'Analyte result (one of several)']/null_flavour",
    "ferrobridge_eu_hdr.context: diagnosticStatus takes Condition.verificationStatus.coding into /content[openEHR-EHR-SECTION.adhoc.v1,'Diagnostic summary']/items[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0004]/value",
    // An extension its url picks, which the definition allows once.
    "ferrobridge_ehds_condition.context: assertedDate takes Condition.extension into /content[openEHR-EHR-SECTION.adhoc.v1,'Problem list']/items[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[at0003]/value (one is chosen by a condition)",
    "ferrobridge_ehds_condition.context: assertedDate.assertedDateValue takes Condition.extension into /content[openEHR-EHR-SECTION.adhoc.v1,'Problem list']/items[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[at0003]/value",
    "ferrobridge_eu_hdr.context: assertedDate takes Condition.extension into /content[openEHR-EHR-SECTION.adhoc.v1,'Diagnostic summary']/items[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[at0003]/value (one is chosen by a condition)",
    "ferrobridge_eu_hdr.context: assertedDate.assertedDateValue takes Condition.extension into /content[openEHR-EHR-SECTION.adhoc.v1,'Diagnostic summary']/items[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[at0003]/value",
    "ferrobridge_eu_mpd_dispense.context: recorded takes MedicationDispense.extension into /context/start_time (one is chosen by a condition)",
    "ferrobridge_eu_mpd_dispense.context: recorded.recordedValue takes MedicationDispense.extension into /context/start_time",
    "ferrobridge_eu_mpd_request.context: order.remainingDispensations.remainingValue takes MedicationRequest.dispenseRequest.extension into /content[openEHR-EHR-INSTRUCTION.medication_order.v3]/activities[at0001]/description[at0002]/items[openEHR-EHR-CLUSTER.medication_authorisation.v0]/items[at0079]/value",
    // Two ranges that do not say for whom they are, or two groups of one range: refused.
    "ferrobridge_ehds_diagnostic_report.context: analyteMeasurement.quantityRanges.quantityReferenceRange.everyGroup.everyAge.high takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/normal_range/upper",
    "ferrobridge_ehds_diagnostic_report.context: analyteMeasurement.quantityRanges.quantityReferenceRange.everyGroup.everyAge.low takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/normal_range/lower",
    "ferrobridge_ehds_diagnostic_report.context: analyteMeasurement.quantityRanges.rangeOfAGroup.untyped.meaning takes Observation.referenceRange.appliesTo into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/other_reference_ranges/meaning",
    "ferrobridge_ehds_laboratory_observation.context: analyteMeasurement.quantityRanges.quantityReferenceRange.everyGroup.everyAge.high takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/normal_range/upper",
    "ferrobridge_ehds_laboratory_observation.context: analyteMeasurement.quantityRanges.quantityReferenceRange.everyGroup.everyAge.low takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/normal_range/lower",
    "ferrobridge_ehds_laboratory_observation.context: analyteMeasurement.quantityRanges.rangeOfAGroup.untyped.meaning takes Observation.referenceRange.appliesTo into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/other_reference_ranges/meaning",
    "ferrobridge_eu_lab_composition.context: analyteMeasurement.quantityRanges.quantityReferenceRange.everyGroup.everyAge.high takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/normal_range/upper",
    "ferrobridge_eu_lab_composition.context: analyteMeasurement.quantityRanges.quantityReferenceRange.everyGroup.everyAge.low takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/normal_range/lower",
    "ferrobridge_eu_lab_composition.context: analyteMeasurement.quantityRanges.rangeOfAGroup.untyped.meaning takes Observation.referenceRange.appliesTo into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/other_reference_ranges/meaning",
    "ferrobridge_eu_laboratory.context: analyteMeasurement.quantityRanges.quantityReferenceRange.everyGroup.everyAge.high takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/normal_range/upper",
    "ferrobridge_eu_laboratory.context: analyteMeasurement.quantityRanges.quantityReferenceRange.everyGroup.everyAge.low takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/normal_range/lower",
    "ferrobridge_eu_laboratory.context: analyteMeasurement.quantityRanges.rangeOfAGroup.untyped.meaning takes Observation.referenceRange.appliesTo into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1,'Pro Laboranalyt']/items[at0001,'Messwert']/value/other_reference_ranges/meaning",
    "ferrobridge_hl7v2_laboratory.context: value.quantityRange.range.high takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0001,'Analyte result']/value/normal_range/upper",
    "ferrobridge_hl7v2_laboratory.context: value.quantityRange.range.low takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0001,'Analyte result']/value/normal_range/lower",
    "ferrobridge_hl7v2_laboratory.context: value.quantityRange.range.highLimit.included takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0001,'Analyte result']/value/normal_range/upper_included",
    "ferrobridge_hl7v2_laboratory.context: value.quantityRange.range.lowLimit.included takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0001,'Analyte result']/value/normal_range/lower_included",
    "ferrobridge_hl7v2_laboratory.context: furtherValue.furtherLimits.limits.high takes Observation.component.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0001,'Analyte result (one of several)']/value/normal_range/upper",
    "ferrobridge_hl7v2_laboratory.context: furtherValue.furtherLimits.limits.low takes Observation.component.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0001,'Analyte result (one of several)']/value/normal_range/lower",
    "ferrobridge_hl7v2_laboratory.context: furtherValue.furtherRange.range.highLimit.included takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0001,'Analyte result (one of several)']/value/normal_range/upper_included",
    "ferrobridge_hl7v2_laboratory.context: furtherValue.furtherRange.range.lowLimit.included takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0001,'Analyte result (one of several)']/value/normal_range/lower_included",
    "ferrobridge_hl7v2_laboratory.context: furtherValue.furtherRange.range.high takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0001,'Analyte result (one of several)']/value/normal_range/upper",
    "ferrobridge_hl7v2_laboratory.context: furtherValue.furtherRange.range.low takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0001,'Analyte result (one of several)']/value/normal_range/lower",
    "ferrobridge_hl7v2_laboratory.context: rangeText takes Observation.referenceRange into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[at0003,'Reference range']/value",
    // Two doses in one dosage: refused when they differ. "orderDirections" writes nothing, and the
    // start and the stop of an order are taken from its one dosage alone.
    "ferrobridge_ehds_medication_use.context: order.dosage.orderDirections takes MedicationStatement.dosage into /content[openEHR-EHR-SECTION.adhoc.v1,'Medication summary']/items[openEHR-EHR-INSTRUCTION.medication_order.v3]/activities[at0001]/description[at0002]",
    "ferrobridge_eu_hdr.context: order.dosage.orderDirections takes MedicationRequest.dosageInstruction into /content[openEHR-EHR-SECTION.adhoc.v1,'Discharge medications']/items[openEHR-EHR-INSTRUCTION.medication_order.v3]/activities[at0001]/description[at0002]",
    "ferrobridge_eu_hdr.context: order.dosage.start takes MedicationRequest.dosageInstruction into /content[openEHR-EHR-SECTION.adhoc.v1,'Discharge medications']/items[openEHR-EHR-INSTRUCTION.medication_order.v3]/activities[at0001]/description[at0002]/items[at0113]/items[at0012]/value (one is chosen by a condition)",
    "ferrobridge_eu_hdr.context: order.dosage.stop takes MedicationRequest.dosageInstruction into /content[openEHR-EHR-SECTION.adhoc.v1,'Discharge medications']/items[openEHR-EHR-INSTRUCTION.medication_order.v3]/activities[at0001]/description[at0002]/items[at0113]/items[at0013]/value (one is chosen by a condition)",
    "ferrobridge_eu_mpd_request.context: doseAndRate.doseQuantity takes MedicationRequest.dosageInstruction.doseAndRate into /content[openEHR-EHR-INSTRUCTION.medication_order.v3]/activities[at0001]/description[at0002]/items[openEHR-EHR-CLUSTER.therapeutic_direction.v1]/items[openEHR-EHR-CLUSTER.dosage.v2]/items[at0144]",
    "ferrobridge_eu_mpd_request.context: doseAndRate.doseRange takes MedicationRequest.dosageInstruction.doseAndRate into /content[openEHR-EHR-INSTRUCTION.medication_order.v3]/activities[at0001]/description[at0002]/items[openEHR-EHR-CLUSTER.therapeutic_direction.v1]/items[openEHR-EHR-CLUSTER.dosage.v2]/items[at0144]",
    "ferrobridge_eu_mpd_request.context: doseAndRate.rateQuantity takes MedicationRequest.dosageInstruction.doseAndRate into /content[openEHR-EHR-INSTRUCTION.medication_order.v3]/activities[at0001]/description[at0002]/items[openEHR-EHR-CLUSTER.therapeutic_direction.v1]/items[openEHR-EHR-CLUSTER.dosage.v2]/items[at0134]",
    "ferrobridge_eu_mpd_request.context: doseAndRate.rateRatio takes MedicationRequest.dosageInstruction.doseAndRate into /content[openEHR-EHR-INSTRUCTION.medication_order.v3]/activities[at0001]/description[at0002]/items[openEHR-EHR-CLUSTER.therapeutic_direction.v1]/items[openEHR-EHR-CLUSTER.dosage.v2]",
    // Two kinds of an advance directive: refused, by the element of the second (#3275).
    "ferrobridge_ehds_advance_directive.context: type takes Consent.category into /content[openEHR-EHR-EVALUATION.advance_care_directive.v2]/data[at0001]/items[at0005]/value (one is chosen by a condition)",
    // Two structures: refused, since one body site never passes for two.
    "ferrobridge_ehds_body_structure.context: includedStructure.structure.structureValue takes BodyStructure.extension.extension into /content[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[openEHR-EHR-CLUSTER.anatomical_location.v1]/items[at0001]/value",
    "ferrobridge_ehds_body_structure.context: includedStructure.laterality.lateralityCode takes BodyStructure.extension into /content[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[openEHR-EHR-CLUSTER.anatomical_location.v1]/items[at0002]/value",
    // Numbers and names the HL7 v2 face writes once, or a condition picks by type.
    "ferrobridge_hl7v2_laboratory.context: name takes Device.deviceName into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[openEHR-EHR-CLUSTER.device.v1]/items[at0001]/value",
    "ferrobridge_hl7v2_laboratory.context: nameFromIdentifier takes Device.identifier into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]/items[openEHR-EHR-CLUSTER.device.v1]/items[at0001]/value (one is chosen by a condition)",
    "ferrobridge_hl7v2_laboratory.context: orderNumbers.filler takes DiagnosticReport.identifier into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/protocol[at0004]/items[at0094]/items[at0063] (one is chosen by a condition)",
    "ferrobridge_hl7v2_laboratory.context: orderNumbers.placer takes DiagnosticReport.identifier into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/protocol[at0004]/items[at0094]/items[at0062] (one is chosen by a condition)",
    "ferrobridge_hl7v2_visit.context: place takes Encounter.location into /context/location",
    // Several of what the record holds one of, such as a composer, a time or a condition of the
    // specimen: refused.
    "ferrobridge_ehds_immunisation.context: doseNumber takes Immunization.protocolApplied into /content[openEHR-EHR-ACTION.medication.v1]/description[at0017]/items[at0025]/value",
    "ferrobridge_hl7v2_vaccination.context: indication takes Immunization.reasonCode into /content[openEHR-EHR-ACTION.medication.v1]/description[at0017]/items[at0156]/value",
    "ferrobridge_hl7v2_vaccination.context: note takes Immunization.note into /content[openEHR-EHR-ACTION.medication.v1]/description[at0017]/items[at0024]/value (one is chosen by a condition)",
    "ferrobridge_ehds_diagnostic_report.context: basedOn.orderIdentifier takes DiagnosticReport.basedOn into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/protocol[at0004]/items[at0094]/items[at0063,'Auftrags-ID des empfangenden Systems']",
    "ferrobridge_ehds_diagnostic_report.context: descriptionOfSpecimen takes Specimen.condition into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.specimen.v1,'Probenmaterial']/items[at0097]/value (one is chosen by a condition)",
    "ferrobridge_ehds_diagnostic_report.context: eventParent.eventTime.resultTimes.resultTime.resultEffective takes DiagnosticReport.result into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/time",
    "ferrobridge_ehds_specimen.context: descriptionOfSpecimen takes Specimen.condition into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.specimen.v1,'Probenmaterial']/items[at0097]/value (one is chosen by a condition)",
    "ferrobridge_eu_imaging.context: eventParent.imagingStudy.description takes DiagnosticReport.imagingStudy into /content[openEHR-EHR-OBSERVATION.imaging_exam_result.v1]/protocol[at0025]/items[at0105]/value",
    "ferrobridge_eu_imaging.context: eventParent.imagingStudy.started takes DiagnosticReport.imagingStudy into /content[openEHR-EHR-OBSERVATION.imaging_exam_result.v1]/data[at0001]/events[at0002]/data[at0003]/items[at0070]/value",
    "ferrobridge_eu_imaging.context: eventParent.imagingStudy.studyStatus takes DiagnosticReport.imagingStudy into /content[openEHR-EHR-OBSERVATION.imaging_exam_result.v1]/protocol[at0025]/items[at0099]/value",
    "ferrobridge_eu_imaging.context: orgName takes DiagnosticReport.performer into /content[openEHR-EHR-OBSERVATION.imaging_exam_result.v1]/protocol[at0025]/items[openEHR-EHR-CLUSTER.organisation.v1]/items[at0001]/value",
    "ferrobridge_eu_lab_composition.context: basedOn.orderIdentifier takes DiagnosticReport.basedOn into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/protocol[at0004]/items[at0094]/items[at0063,'Auftrags-ID des empfangenden Systems']",
    "ferrobridge_eu_lab_composition.context: descriptionOfSpecimen takes Specimen.condition into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.specimen.v1,'Probenmaterial']/items[at0097]/value (one is chosen by a condition)",
    "ferrobridge_eu_lab_composition.context: eventParent.eventTime.resultTimes.resultTime.resultEffective takes DiagnosticReport.result into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/time",
    "ferrobridge_eu_laboratory.context: basedOn.orderIdentifier takes DiagnosticReport.basedOn into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/protocol[at0004]/items[at0094]/items[at0063,'Auftrags-ID des empfangenden Systems']",
    "ferrobridge_eu_laboratory.context: descriptionOfSpecimen takes Specimen.condition into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/data[at0003]/items[openEHR-EHR-CLUSTER.specimen.v1,'Probenmaterial']/items[at0097]/value (one is chosen by a condition)",
    "ferrobridge_eu_laboratory.context: eventParent.eventTime.resultTimes.resultTime.resultEffective takes DiagnosticReport.result into /content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1,'Laborbefund']/data[at0001]/events[at0002]/time",
    "ferrobridge_eu_mpd_dispense.context: performer takes MedicationDispense.performer into /composer",
    "ferrobridge_eu_mpd_dispense.context: substitutionReason takes MedicationDispense.substitution.reason into /content[openEHR-EHR-ACTION.medication.v1]/description[at0017]/items[at0133]/value",
    // Two results of one measurement of an electrocardiogram, or two components of one name in a
    // measurement: refused, unless both say the same.
    "ferrobridge_ecg_report.context: eventParent.atrialHeartRate.observation.value takes DiagnosticReport.result into /content[openEHR-EHR-OBSERVATION.ecg_result.v1]/data[at0001]/events[at0002]/data[at0005]/items[at0094]/value (one is chosen by a condition)",
    "ferrobridge_ecg_report.context: eventParent.pAxis.observation.value takes DiagnosticReport.result into /content[openEHR-EHR-OBSERVATION.ecg_result.v1]/data[at0001]/events[at0002]/data[at0005]/items[at0020] (one is chosen by a condition)",
    "ferrobridge_ecg_report.context: eventParent.prInterval.observation.value takes DiagnosticReport.result into /content[openEHR-EHR-OBSERVATION.ecg_result.v1]/data[at0001]/events[at0002]/data[at0005]/items[at0012]/value (one is chosen by a condition)",
    "ferrobridge_ecg_report.context: eventParent.qrsAxis.observation.value takes DiagnosticReport.result into /content[openEHR-EHR-OBSERVATION.ecg_result.v1]/data[at0001]/events[at0002]/data[at0005]/items[at0021] (one is chosen by a condition)",
    "ferrobridge_ecg_report.context: eventParent.qrsDuration.observation.value takes DiagnosticReport.result into /content[openEHR-EHR-OBSERVATION.ecg_result.v1]/data[at0001]/events[at0002]/data[at0005]/items[at0014]/value (one is chosen by a condition)",
    "ferrobridge_ecg_report.context: eventParent.qtInterval.observation.value takes DiagnosticReport.result into /content[openEHR-EHR-OBSERVATION.ecg_result.v1]/data[at0001]/events[at0002]/data[at0005]/items[at0007]/value (one is chosen by a condition)",
    "ferrobridge_ecg_report.context: eventParent.qtcInterval.observation.algorithm takes DiagnosticReport.result into /content[openEHR-EHR-OBSERVATION.ecg_result.v1]/protocol[at0003]/items[at0025]/value (one is chosen by a condition)",
    "ferrobridge_ecg_report.context: eventParent.qtcInterval.observation.value takes DiagnosticReport.result into /content[openEHR-EHR-OBSERVATION.ecg_result.v1]/data[at0001]/events[at0002]/data[at0005]/items[at0008]/value (one is chosen by a condition)",
    "ferrobridge_ecg_report.context: eventParent.rrInterval.observation.value takes DiagnosticReport.result into /content[openEHR-EHR-OBSERVATION.ecg_result.v1]/data[at0001]/events[at0002]/data[at0005]/items[at0105]/value (one is chosen by a condition)",
    "ferrobridge_ecg_report.context: eventParent.tAxis.observation.value takes DiagnosticReport.result into /content[openEHR-EHR-OBSERVATION.ecg_result.v1]/data[at0001]/events[at0002]/data[at0005]/items[at0022] (one is chosen by a condition)",
    "ferrobridge_ecg_report.context: eventParent.ventricularHeartRate.observation.value takes DiagnosticReport.result into /content[openEHR-EHR-OBSERVATION.ecg_result.v1]/data[at0001]/events[at0002]/data[at0005]/items[at0013]/value (one is chosen by a condition)",
    "ferrobridge_spirometry_report.context: eventParent.flowRate.observation.measurement.challenge.held takes Observation.component into /content[openEHR-EHR-OBSERVATION.spirometry_result.v2]/protocol[at0029]/items[at0192]/value",
    "ferrobridge_spirometry_report.context: eventParent.flowRate.observation.measurement.ofPredicted.held takes Observation.component into /content[openEHR-EHR-OBSERVATION.spirometry_result.v2]/data[at0001]/events[at0002]/data[at0003]/items[at0057]/items[at0122]/value",
    "ferrobridge_spirometry_report.context: eventParent.flowRate.observation.measurement.predicted.held takes Observation.component into /content[openEHR-EHR-OBSERVATION.spirometry_result.v2]/data[at0001]/events[at0002]/data[at0003]/items[at0057]/items[at0008]/value",
    "ferrobridge_spirometry_report.context: eventParent.pressure.observation.measurement.challenge.held takes Observation.component into /content[openEHR-EHR-OBSERVATION.spirometry_result.v2]/protocol[at0029]/items[at0192]/value",
    "ferrobridge_spirometry_report.context: eventParent.pressure.observation.measurement.ofPredicted.held takes Observation.component into /content[openEHR-EHR-OBSERVATION.spirometry_result.v2]/data[at0001]/events[at0002]/data[at0003]/items[at0156]/items[at0167]/value",
    "ferrobridge_spirometry_report.context: eventParent.pressure.observation.measurement.predicted.held takes Observation.component into /content[openEHR-EHR-OBSERVATION.spirometry_result.v2]/data[at0001]/events[at0002]/data[at0003]/items[at0156]/items[at0166]/value",
    "ferrobridge_spirometry_report.context: eventParent.ratio.observation.measurement.challenge.held takes Observation.component into /content[openEHR-EHR-OBSERVATION.spirometry_result.v2]/protocol[at0029]/items[at0192]/value",
    "ferrobridge_spirometry_report.context: eventParent.ratio.observation.measurement.predicted.held takes Observation.component into /content[openEHR-EHR-OBSERVATION.spirometry_result.v2]/data[at0001]/events[at0002]/data[at0003]/items[at0055]/items[at0018]/value",
    "ferrobridge_spirometry_report.context: eventParent.volume.observation.measurement.challenge.held takes Observation.component into /content[openEHR-EHR-OBSERVATION.spirometry_result.v2]/protocol[at0029]/items[at0192]/value",
    "ferrobridge_spirometry_report.context: eventParent.volume.observation.measurement.ofPredicted.held takes Observation.component into /content[openEHR-EHR-OBSERVATION.spirometry_result.v2]/data[at0001]/events[at0002]/data[at0003]/items[at0052]/items[at0044]/value",
    "ferrobridge_spirometry_report.context: eventParent.volume.observation.measurement.predicted.held takes Observation.component into /content[openEHR-EHR-OBSERVATION.spirometry_result.v2]/data[at0001]/events[at0002]/data[at0003]/items[at0052]/items[at0054]/value",
];
