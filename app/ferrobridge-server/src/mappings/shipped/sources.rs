// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The source files of the templates the shipped sets map over, embedded.
//!
//! `crates/eehrxf/templates/` holds each template as an OPT 1.4 or as an
//! ADL 2 artefact beside the archetypes it is built against. No specification
//! governs where a template is shipped: our own design.

/// One source file: its name and its text.
pub(super) type Source = (&'static str, &'static str);

/// Embeds the file at `$path` below the `eehrxf` crate.
macro_rules! source {
    ($path:literal) => {
        (
            $path,
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../crates/eehrxf/",
                $path
            )),
        )
    };
}

/// The operational templates in OPT 1.4.
///
/// A CDR keeps a template for good once a record names it, so from v0.0.44 on,
/// the first release that stores templates itself, a template whose content
/// changes gets a new version and never keeps its identifier: a minor one when
/// every record under the earlier version stays valid, a major one otherwise
/// (openEHR AM Identification §4.4). The same holds for [`ADL`].
pub(super) const OPT14: &[Source] = &[
    source!("mappings/laboratory/ferrobridge_laborbericht.opt"),
    source!("templates/hl7v2-document/ferrobridge_document.opt"),
    source!("templates/hl7v2-laboratory/ferrobridge_laboratory_report.opt"),
    source!("templates/hl7v2-vaccination/ferrobridge_vaccination.opt"),
    source!("templates/hl7v2-visit/ferrobridge_visit.opt"),
    source!("templates/kds-laborauftrag/KDS_Laborauftrag.opt"),
    source!("templates/kds-laborbericht/KDS_Laborbericht.opt"),
    source!("templates/organisation.opt"),
];

/// The ADL artefacts: every archetype a template is built against, and every
/// ADL 2 template and demographic definition.
pub(super) const ADL: &[Source] = &[
    source!("templates/ckm/discharge/openEHR-EHR-ACTION.procedure.v1.adl"),
    source!("templates/ckm/discharge/openEHR-EHR-COMPOSITION.transfer_summary.v1.adl"),
    source!("templates/ckm/discharge/openEHR-EHR-EVALUATION.problem_diagnosis.v1.adl"),
    source!("templates/ckm/ehds/openEHR-EHR-ADMIN_ENTRY.travel_event.v0.adl"),
    source!("templates/ckm/ehds/openEHR-EHR-CLUSTER.media_file.v1.adl"),
    source!("templates/ckm/ehds/openEHR-EHR-EVALUATION.advance_care_directive.v2.adl"),
    source!("templates/ckm/ehds/openEHR-EHR-EVALUATION.obstetric_summary.v1.adl"),
    source!("templates/ckm/ehds/openEHR-EHR-EVALUATION.precaution.v1.adl"),
    source!("templates/ckm/ehds/openEHR-EHR-EVALUATION.reason_for_encounter.v1.adl"),
    source!("templates/ckm/ehds/openEHR-EHR-INSTRUCTION.care_plan_request.v0.adl"),
    source!("templates/ckm/ehds/openEHR-EHR-OBSERVATION.body_weight.v2.adl"),
    source!("templates/ckm/ehds/openEHR-EHR-OBSERVATION.pregnancy_assertion.v0.adl"),
    source!("templates/ckm/imaging/openEHR-EHR-OBSERVATION.imaging_exam_result.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-ACTION.informed_consent.v0.adl"),
    source!("templates/ckm/library/openEHR-EHR-CLUSTER.address.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-CLUSTER.adverse_reaction_event.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-CLUSTER.anatomical_location.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-CLUSTER.case_identification.v0.adl"),
    source!("templates/ckm/library/openEHR-EHR-CLUSTER.clinical_evidence.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-CLUSTER.device.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-CLUSTER.laboratory_test_analyte.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-CLUSTER.organisation.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-CLUSTER.person.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-CLUSTER.problem_qualifier.v2.adl"),
    source!("templates/ckm/library/openEHR-EHR-CLUSTER.specimen.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-CLUSTER.structured_name.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-CLUSTER.timing_nondaily.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-COMPOSITION.medication_list.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-COMPOSITION.report-result.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-COMPOSITION.report.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-EVALUATION.absence.v2.adl"),
    source!("templates/ckm/library/openEHR-EHR-EVALUATION.adverse_reaction_risk.v2.adl"),
    source!("templates/ckm/library/openEHR-EHR-EVALUATION.device_summary.v0.adl"),
    source!("templates/ckm/library/openEHR-EHR-EVALUATION.exclusion_global.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-EVALUATION.gender.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-INSTRUCTION.service_request.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-OBSERVATION.laboratory_test_result.v1.adl"),
    source!("templates/ckm/library/openEHR-EHR-OBSERVATION.medication_statement.v0.adl"),
    source!("templates/ckm/medication/openEHR-EHR-ACTION.medication.v1.adl"),
    source!("templates/ckm/medication/openEHR-EHR-CLUSTER.dosage.v2.adl"),
    source!("templates/ckm/medication/openEHR-EHR-CLUSTER.medication.v2.adl"),
    source!("templates/ckm/medication/openEHR-EHR-CLUSTER.medication_authorisation.v0.adl"),
    source!("templates/ckm/medication/openEHR-EHR-CLUSTER.medication_order_summary.v0.adl"),
    source!("templates/ckm/medication/openEHR-EHR-CLUSTER.medication_supply_amount.v0.adl"),
    source!("templates/ckm/medication/openEHR-EHR-CLUSTER.therapeutic_direction.v1.adl"),
    source!("templates/ckm/medication/openEHR-EHR-CLUSTER.timing_daily.v1.adl"),
    source!("templates/ckm/medication/openEHR-EHR-COMPOSITION.encounter.v1.adl"),
    source!("templates/ckm/medication/openEHR-EHR-COMPOSITION.health_summary.v1.adl"),
    source!("templates/ckm/medication/openEHR-EHR-INSTRUCTION.medication_order.v3.adl"),
    source!("templates/ckm/medication/openEHR-EHR-SECTION.adhoc.v1.adl"),
    source!("templates/ckm/medication/openEHR-EHR-SECTION.immunisation_list.v0.adl"),
    source!("templates/ckm/test-report/openEHR-EHR-OBSERVATION.ecg_result.v1.adl"),
    source!("templates/ckm/test-report/openEHR-EHR-OBSERVATION.spirometry_result.v2.adl"),
    source!("templates/ferrobridge_discharge_report.adlt"),
    source!("templates/ferrobridge_ehds_administration.adlt"),
    source!("templates/ferrobridge_ehds_record.adlt"),
    source!("templates/ferrobridge_imaging_report.adlt"),
    source!("templates/ferrobridge_medication.adlt"),
    source!("templates/ferrobridge_patient_summary.adlt"),
    source!("templates/ferrobridge_related_person.adls"),
    source!("templates/ferrobridge_test_report.adlt"),
    source!("templates/ferroehr-patient/openEHR-DEMOGRAPHIC-PERSON.patient.v1.0.0.adls"),
    source!("templates/ferroehr-patient/openEHR-DEMOGRAPHIC-PERSON.patient.v3.0.0.adls"),
    source!(
        "templates/ferroehr-professional/openEHR-DEMOGRAPHIC-PERSON.healthcare_professional.v1.0.0.adls"
    ),
    source!(
        "templates/ferroehr-professional/openEHR-DEMOGRAPHIC-ROLE.healthcare_professional.v1.0.0.adls"
    ),
];

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::{ADL, OPT14};

    #[test]
    fn every_template_file_the_crate_ships_is_embedded() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/eehrxf");
        let mut shipped = BTreeSet::new();
        for directory in ["mappings", "templates"] {
            let files = crate::walk::files(&root.join(directory), |path| {
                crate::walk::has_extension(path, &["opt", "adl", "adls", "adlt"])
            })
            .expect("the shipped files are listed");
            for file in files {
                let relative = file
                    .strip_prefix(&root)
                    .expect("the file is below the crate");
                shipped.insert(relative.to_string_lossy().into_owned());
            }
        }
        let embedded: BTreeSet<String> = OPT14
            .iter()
            .chain(ADL)
            .map(|(name, _)| (*name).to_owned())
            .collect();
        assert_eq!(shipped, embedded);
    }
}
