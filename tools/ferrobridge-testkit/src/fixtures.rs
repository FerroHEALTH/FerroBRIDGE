// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The synthetic fixtures the suites commit and map.
//!
//! Every byte here is invented for the tests: no clinical content, no real
//! identifier, no extract from any system. Identifier and code systems sit
//! under `http://example.org`, which RFC 6761 §6.5 reserves for documentation
//! and examples, except where a FHIR required binding fixes the system.
//!
//! Some fixtures name systems outside that domain. [`KDS_DIAGNOSE_OPT`],
//! [`KDS_PERSON_OPT`], [`KDS_LABORAUFTRAG_OPT`] and [`KDS_LABORBERICHT_OPT`]
//! are published operational templates and [`CKM_MEDICATION_ARCHETYPES`],
//! [`CKM_DISCHARGE_ARCHETYPES`], [`CKM_IMAGING_ARCHETYPES`], [`CKM_EHDS_ARCHETYPES`], [`CKM_LIBRARY_ARCHETYPES`]
//! and [`CKM_HIGHMED_ARCHETYPES`] published archetypes, vendored verbatim
//! with their provenance beside them: a template or an archetype carries
//! constraints, never patient content.
//! [`KDS_DIAGNOSE_CONDITION`] is synthetic, and names the profile and the
//! systems and extension URLs the published KDS mappings match on, because a
//! mapping condition only admits the value it names.

/// One vendored CKM medication archetype as `(file name, source)`.
macro_rules! ckm_medication {
    ($file:literal) => {
        (
            $file,
            include_str!(concat!(
                "../../../crates/eehrxf/templates/ckm/medication/",
                $file
            )),
        )
    };
}

/// One vendored CKM imaging archetype as `(file name, source)`.
macro_rules! ckm_imaging {
    ($file:literal) => {
        (
            $file,
            include_str!(concat!(
                "../../../crates/eehrxf/templates/ckm/imaging/",
                $file
            )),
        )
    };
}

/// One vendored CKM archetype of the medical test report template as
/// `(file name, source)`.
macro_rules! ckm_test_report {
    ($file:literal) => {
        (
            $file,
            include_str!(concat!(
                "../../../crates/eehrxf/templates/ckm/test-report/",
                $file
            )),
        )
    };
}

/// One vendored CKM archetype of the EHDS record template as
/// `(file name, source)`.
macro_rules! ckm_ehds {
    ($file:literal) => {
        (
            $file,
            include_str!(concat!("../../../crates/eehrxf/templates/ckm/ehds/", $file)),
        )
    };
}

/// One vendored CKM archetype of the mapping library templates as
/// `(file name, source)`.
macro_rules! ckm_library {
    ($file:literal) => {
        (
            $file,
            include_str!(concat!(
                "../../../crates/eehrxf/templates/ckm/library/",
                $file
            )),
        )
    };
}

/// A synthetic operational template: one `EVALUATION` with one `DV_TEXT`
/// element under an `ITEM_TREE`.
///
/// The template identifier is `ferrobridge.minimal_evaluation.v1`.
pub const MINIMAL_EVALUATION_OPT: &str = include_str!("../fixtures/opt/minimal_evaluation.opt");

/// The template identifier [`MINIMAL_EVALUATION_OPT`] declares.
pub const MINIMAL_EVALUATION_TEMPLATE_ID: &str = "ferrobridge.minimal_evaluation.v1";

/// A synthetic party operational template rooted at one `PERSON`.
///
/// The root is the synthetic archetype
/// `openEHR-DEMOGRAPHIC-PERSON.ferrobridge_person.v1`, with one
/// `PARTY_IDENTITY` holding a `DV_TEXT` name element and a `details` tree
/// holding a `DV_IDENTIFIER` element. Every `openEHR-DEMOGRAPHIC-*` archetype in the international CKM is a v0
/// draft, so the party tests run against this synthetic template. The
/// template identifier is `ferrobridge.person.v1`.
pub const PERSON_OPT: &str = include_str!("../fixtures/opt/person.opt");

/// The template identifier [`PERSON_OPT`] declares.
pub const PERSON_TEMPLATE_ID: &str = "ferrobridge.person.v1";

/// A synthetic party operational template rooted at one `ORGANISATION`.
///
/// The root is the synthetic archetype
/// `openEHR-DEMOGRAPHIC-ORGANISATION.ferrobridge_organisation.v1`, shaped as
/// [`PERSON_OPT`] is. The template identifier is
/// `ferrobridge.organisation.v1`.
pub const ORGANISATION_OPT: &str =
    include_str!("../../../crates/eehrxf/templates/organisation.opt");

/// The template identifier [`ORGANISATION_OPT`] declares.
pub const ORGANISATION_TEMPLATE_ID: &str = "ferrobridge.organisation.v1";

/// A synthetic party operational template rooted at one `ROLE`.
///
/// The root is the synthetic archetype
/// `openEHR-DEMOGRAPHIC-ROLE.ferrobridge_role.v1`, shaped as [`PERSON_OPT`]
/// is. The template identifier is `ferrobridge.role.v1`.
pub const ROLE_OPT: &str = include_str!("../fixtures/opt/role.opt");

/// The template identifier [`ROLE_OPT`] declares.
pub const ROLE_TEMPLATE_ID: &str = "ferrobridge.role.v1";

/// A synthetic operational template shaped like a diagnosis mapping chain.
///
/// One `COMPOSITION` holds one `EVALUATION` with the at-codes and the two
/// slotted `CLUSTER`s the diagnosis mappings of the FHIRconnect mapping
/// library write. The template identifier is `ferrobridge.diagnose.v1`.
pub const DIAGNOSE_OPT: &str = include_str!("../fixtures/opt/diagnose.opt");

/// The template identifier [`DIAGNOSE_OPT`] declares.
pub const DIAGNOSE_TEMPLATE_ID: &str = "ferrobridge.diagnose.v1";

/// A synthetic operational template whose diagnoses repeat.
///
/// Its `COMPOSITION` holds one or more of the `EVALUATION`s of
/// [`DIAGNOSE_OPT`], so the start archetype of a diagnosis context repeats
/// among the composition's `content`. The template identifier is
/// `ferrobridge.diagnoses.v1`.
pub const DIAGNOSES_OPT: &str = include_str!("../fixtures/opt/diagnoses.opt");

/// The template identifier [`DIAGNOSES_OPT`] declares.
pub const DIAGNOSES_TEMPLATE_ID: &str = "ferrobridge.diagnoses.v1";

/// A synthetic operational template whose diagnoses sit inside a section.
///
/// It holds the diagnoses of [`DIAGNOSE_OPT`] inside one `SECTION.adhoc.v1`,
/// so the start archetype of a diagnosis context sits below a section. The
/// template identifier is `ferrobridge.diagnose_sectioned.v1`.
pub const DIAGNOSE_SECTIONED_OPT: &str = include_str!("../fixtures/opt/diagnose_sectioned.opt");

/// The template identifier [`DIAGNOSE_SECTIONED_OPT`] declares.
pub const DIAGNOSE_SECTIONED_TEMPLATE_ID: &str = "ferrobridge.diagnose_sectioned.v1";

/// A synthetic operational template with the diagnoses of [`DIAGNOSE_OPT`] in
/// two sections, so a diagnosis context has two roots.
pub const DIAGNOSE_TWO_SECTIONS_OPT: &str =
    include_str!("../fixtures/opt/diagnose_two_sections.opt");
/// The template identifier [`DIAGNOSE_TWO_SECTIONS_OPT`] declares.
pub const DIAGNOSE_TWO_SECTIONS_TEMPLATE_ID: &str = "ferrobridge.diagnose_two_sections.v1";

/// A synthetic operational template shaped like a laboratory report.
///
/// One `COMPOSITION` holds any number of
/// `OBSERVATION.laboratory_test_result.v1`, each with one repeating `EVENT`
/// whose item tree slots any number of `CLUSTER.laboratory_test_analyte.v1`
/// (a coded name, a `DV_QUANTITY` result and a result time) and at most one
/// `CLUSTER.specimen.v1` (a coded type and a received time). The at-codes are
/// the ones the OMOCL laboratory mappings write. The template identifier is
/// `ferrobridge.laboratory_report.v1`.
pub const LABORATORY_REPORT_OPT: &str = include_str!("../fixtures/opt/laboratory_report.opt");

/// The template identifier [`LABORATORY_REPORT_OPT`] declares.
pub const LABORATORY_REPORT_TEMPLATE_ID: &str = "ferrobridge.laboratory_report.v1";

/// A synthetic FLAT composition of [`LABORATORY_REPORT_OPT`]: one result with
/// two analytes (the second without a result time) and one specimen.
pub const LABORATORY_REPORT_FLAT: &str =
    include_str!("../fixtures/composition/laboratory_report.flat.json");

/// The published `KDS_Diagnose` operational template, vendored verbatim.
///
/// One `COMPOSITION.report.v1` holding `EVALUATION.problem_diagnosis.v1` with
/// its slotted clusters, the template the FHIR round trip runs against.
/// `scripts/vendor/kds-diagnose-opt.sh` fetches it at the commit
/// `docs/VERSIONS.md` pins, and `PROVENANCE.md` beside it records its source
/// and licence.
pub const KDS_DIAGNOSE_OPT: &str = include_str!("../fixtures/opt/kds/KDS_Diagnose.opt");

/// The template identifier [`KDS_DIAGNOSE_OPT`] declares.
pub const KDS_DIAGNOSE_TEMPLATE_ID: &str = "KDS_Diagnose";

/// The published `KDS_Person` operational template, vendored verbatim.
///
/// One `COMPOSITION.person.v0` holding `ADMIN_ENTRY.person_data.v0` with its
/// slotted person, name, address and birth clusters, `EVALUATION.gender.v1`
/// and `ADMIN_ENTRY.versicherungsinformationen.v0`, the template the FHIR
/// `Patient` round trip runs against. `scripts/vendor/kds-person-opt.sh`
/// fetches it at the commit `docs/VERSIONS.md` pins, and `PROVENANCE.md`
/// beside it records its source and licence.
pub const KDS_PERSON_OPT: &str = include_str!("../fixtures/opt/kds-person/KDS_Person.opt");

/// The template identifier [`KDS_PERSON_OPT`] declares.
pub const KDS_PERSON_TEMPLATE_ID: &str = "KDS_Person";

/// The reference CDR's professional `PERSON`, an id-coded ADL 2 archetype,
/// vendored verbatim.
///
/// The definition `FerroEHR` v6.0.0-rc9 stores for its healthcare professionals and
/// serves only on the `adl2` template route: the person's identifiers in
/// `details`, the name in `identities` and a work email in `contacts`, every
/// node named by an id-code (ADL 2.4 §4.2.5). `scripts/vendor/ferroehr-professional.sh`
/// fetches it at the commit `docs/VERSIONS.md` pins, and `PROVENANCE.md`
/// beside it records its source and licence.
pub const FERROEHR_PROFESSIONAL_PERSON_ADL2: &str = include_str!(
    "../../../crates/eehrxf/templates/ferroehr-professional/openEHR-DEMOGRAPHIC-PERSON.healthcare_professional.v1.0.0.adls"
);

/// The archetype id, and the template id the reference CDR serves it under,
/// of [`FERROEHR_PROFESSIONAL_PERSON_ADL2`].
pub const FERROEHR_PROFESSIONAL_PERSON_ID: &str =
    "openEHR-DEMOGRAPHIC-PERSON.healthcare_professional.v1.0.0";

/// The reference CDR's professional `ROLE`, an id-coded ADL 2 archetype,
/// vendored verbatim beside [`FERROEHR_PROFESSIONAL_PERSON_ADL2`].
///
/// The role the reference CDR's party binding writes for a provisioned
/// professional, which a `PERSON` must perform to bind a login.
pub const FERROEHR_PROFESSIONAL_ROLE_ADL2: &str = include_str!(
    "../../../crates/eehrxf/templates/ferroehr-professional/openEHR-DEMOGRAPHIC-ROLE.healthcare_professional.v1.0.0.adls"
);

/// The archetype id, and the template id the reference CDR serves it under,
/// of [`FERROEHR_PROFESSIONAL_ROLE_ADL2`].
pub const FERROEHR_PROFESSIONAL_ROLE_ID: &str =
    "openEHR-DEMOGRAPHIC-ROLE.healthcare_professional.v1.0.0";

/// The reference CDR's patient `PERSON`, an id-coded ADL 2 archetype,
/// vendored verbatim.
///
/// The definition the reference CDR loads for the subjects of its EHRs: the
/// patient's identifiers, date of birth and sex in `details`, the name in
/// `identities`, and contacts and relationships beside them.
/// `scripts/vendor/ferroehr-patient.sh` fetches it at the commit
/// `docs/VERSIONS.md` pins, and `PROVENANCE.md` beside it records its source
/// and licence.
pub const FERROEHR_PATIENT_PERSON_ADL2: &str = include_str!(
    "../../../crates/eehrxf/templates/ferroehr-patient/openEHR-DEMOGRAPHIC-PERSON.patient.v1.0.0.adls"
);

/// The archetype id, and the template id the reference CDR serves it under,
/// of [`FERROEHR_PATIENT_PERSON_ADL2`].
pub const FERROEHR_PATIENT_PERSON_ID: &str = "openEHR-DEMOGRAPHIC-PERSON.patient.v1.0.0";

/// FerroBRIDGE's ADL 2 `PERSON` of a person related to a patient.
///
/// The identifiers, the date of birth and the name of the person, and one
/// `PARTY_RELATIONSHIP` whose target is the patient's `PERSON` and whose
/// details code the kind of relationship.
pub const FERROBRIDGE_RELATED_PERSON_ADL2: &str =
    include_str!("../../../crates/eehrxf/templates/ferrobridge_related_person.adls");

/// The archetype id, and the template id a CDR serves it under, of
/// [`FERROBRIDGE_RELATED_PERSON_ADL2`].
pub const FERROBRIDGE_RELATED_PERSON_ID: &str =
    "openEHR-DEMOGRAPHIC-PERSON.ferrobridge_related_person.v1.0.0";

/// The published `KDS_Prozedur` operational template, vendored verbatim.
///
/// One `COMPOSITION.report.v1` holding `ACTION.procedure.v1` with its
/// anatomical location and case identification clusters.
/// `scripts/vendor/kds-prozedur-opt.sh` fetches it at the commit
/// `docs/VERSIONS.md` pins, and `PROVENANCE.md` beside it records its source
/// and licence.
pub const KDS_PROZEDUR_OPT: &str = include_str!("../fixtures/opt/kds-prozedur/KDS_Prozedur.opt");

/// The template identifier [`KDS_PROZEDUR_OPT`] declares.
pub const KDS_PROZEDUR_TEMPLATE_ID: &str = "KDS_Prozedur";

/// The published `KDS_Laborauftrag` operational template, vendored verbatim.
///
/// One `COMPOSITION.request.v1` holding `INSTRUCTION.service_request.v1` with
/// its slotted specimen, case identification and requester organisation
/// clusters, the template the FHIR `ServiceRequest` and `Organization` round
/// trip runs against. `scripts/vendor/kds-laborauftrag-opt.sh` fetches it at
/// the commit `docs/VERSIONS.md` pins, and `PROVENANCE.md` beside it records
/// its source and licence.
pub const KDS_LABORAUFTRAG_OPT: &str =
    include_str!("../../../crates/eehrxf/templates/kds-laborauftrag/KDS_Laborauftrag.opt");

/// The template identifier [`KDS_LABORAUFTRAG_OPT`] declares.
pub const KDS_LABORAUFTRAG_TEMPLATE_ID: &str = "KDS_Laborauftrag";

/// The published `KDS_Laborbericht` operational template.
///
/// One `COMPOSITION.report-result.v1` holding
/// `OBSERVATION.laboratory_test_result.v1` with its analyte and specimen
/// clusters, the template the HL7 Europe Laboratory 2.0.0 round trip runs
/// against. `scripts/vendor/kds-laborbericht-opt.sh` fetches it at the commit
/// `docs/VERSIONS.md` pins, and `PROVENANCE.md` beside it records its source
/// and licence.
pub const KDS_LABORBERICHT_OPT: &str =
    include_str!("../../../crates/eehrxf/templates/kds-laborbericht/KDS_Laborbericht.opt");

/// FerroBRIDGE's ADL 2 medication template, with its template overlays.
///
/// An encounter `COMPOSITION` holding one `INSTRUCTION.medication_order.v3`
/// and one `ACTION.medication.v1`, the overlays filling the medication,
/// therapeutic direction, dosage and daily timing slots, at-coded with the
/// ADL 1.4 codes of [`CKM_MEDICATION_ARCHETYPES`]. A suite builds the ADL 2
/// operational template from the two at test time. The template identifier
/// is [`FERROBRIDGE_MEDICATION_TEMPLATE_ID`].
pub const FERROBRIDGE_MEDICATION_TEMPLATE: &str =
    include_str!("../../../crates/eehrxf/templates/ferrobridge_medication.adlt");

/// The template identifier [`FERROBRIDGE_MEDICATION_TEMPLATE`] declares.
pub const FERROBRIDGE_MEDICATION_TEMPLATE_ID: &str =
    "openEHR-EHR-COMPOSITION.ferrobridge_medication.v1.0.0";

/// FerroBRIDGE's ADL 2 patient summary template, with its template
/// overlays.
///
/// A health summary `COMPOSITION` holding six sections: five ad hoc
/// `SECTION`s named for the problem list (`EVALUATION.problem_diagnosis.v1`),
/// the allergies and intolerances (`EVALUATION.adverse_reaction_risk.v2`), the
/// medication summary (`INSTRUCTION.medication_order.v3` and
/// `ACTION.medication.v1`), the history of procedures (`ACTION.procedure.v1`)
/// and the medical devices (`EVALUATION.device_summary.v0`), and the
/// vaccination list `SECTION` whose
/// "Vaccinations administered" slot holds `ACTION.medication.v1`. A suite
/// builds the ADL 2 operational template from it,
/// [`CKM_MEDICATION_ARCHETYPES`] and [`CKM_PATIENT_SUMMARY_ARCHETYPES`] at test
/// time. The template identifier is
/// [`FERROBRIDGE_PATIENT_SUMMARY_TEMPLATE_ID`].
pub const FERROBRIDGE_PATIENT_SUMMARY_TEMPLATE: &str =
    include_str!("../../../crates/eehrxf/templates/ferrobridge_patient_summary.adlt");

/// The template identifier [`FERROBRIDGE_PATIENT_SUMMARY_TEMPLATE`] declares.
pub const FERROBRIDGE_PATIENT_SUMMARY_TEMPLATE_ID: &str =
    "openEHR-EHR-COMPOSITION.ferrobridge_patient_summary.v1.1.0";

/// The thirteen published CKM archetypes of [`FERROBRIDGE_MEDICATION_TEMPLATE`]
/// and [`FERROBRIDGE_PATIENT_SUMMARY_TEMPLATE`].
///
/// Each is `(file name, ADL 1.4 source)`: the seven the medication template
/// specialises, the three clusters the medication order's authorisation,
/// order summary and dispense amount slots admit, and the health summary
/// composition, ad hoc section and vaccination list section the patient
/// summary template specialises.
///
/// `scripts/vendor/ckm-medication.sh` fetches them at the CKM mirror commit
/// `docs/VERSIONS.md` pins, and `PROVENANCE.md` beside them records their
/// source and licence.
pub const CKM_MEDICATION_ARCHETYPES: [(&str, &str); 13] = [
    ckm_medication!("openEHR-EHR-COMPOSITION.encounter.v1.adl"),
    ckm_medication!("openEHR-EHR-INSTRUCTION.medication_order.v3.adl"),
    ckm_medication!("openEHR-EHR-ACTION.medication.v1.adl"),
    ckm_medication!("openEHR-EHR-CLUSTER.medication.v2.adl"),
    ckm_medication!("openEHR-EHR-CLUSTER.therapeutic_direction.v1.adl"),
    ckm_medication!("openEHR-EHR-CLUSTER.dosage.v2.adl"),
    ckm_medication!("openEHR-EHR-CLUSTER.timing_daily.v1.adl"),
    ckm_medication!("openEHR-EHR-CLUSTER.medication_authorisation.v0.adl"),
    ckm_medication!("openEHR-EHR-CLUSTER.medication_order_summary.v0.adl"),
    ckm_medication!("openEHR-EHR-CLUSTER.medication_supply_amount.v0.adl"),
    ckm_medication!("openEHR-EHR-COMPOSITION.health_summary.v1.adl"),
    ckm_medication!("openEHR-EHR-SECTION.adhoc.v1.adl"),
    ckm_medication!("openEHR-EHR-SECTION.immunisation_list.v0.adl"),
];

/// FerroBRIDGE's ADL 2 discharge report template, with its template
/// overlays.
///
/// A transfer of care summary `COMPOSITION`, whose context is the hospital
/// stay, holding three ad hoc `SECTION`s: a diagnostic summary with
/// `EVALUATION.problem_diagnosis.v1`, significant procedures with
/// `ACTION.procedure.v1` and discharge medications with
/// `INSTRUCTION.medication_order.v3`. A suite builds the ADL 2 operational
/// template from it, [`CKM_DISCHARGE_ARCHETYPES`] and
/// [`CKM_MEDICATION_ARCHETYPES`] at test time. The template identifier is
/// [`FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE_ID`].
pub const FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE: &str =
    include_str!("../../../crates/eehrxf/templates/ferrobridge_discharge_report.adlt");

/// The template identifier [`FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE`] declares.
pub const FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE_ID: &str =
    "openEHR-EHR-COMPOSITION.ferrobridge_discharge_report.v1.1.0";

/// One vendored CKM discharge archetype as `(file name, source)`.
macro_rules! ckm_discharge {
    ($file:literal) => {
        (
            $file,
            include_str!(concat!(
                "../../../crates/eehrxf/templates/ckm/discharge/",
                $file
            )),
        )
    };
}

/// The three published CKM archetypes [`FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE`]
/// adds to [`CKM_MEDICATION_ARCHETYPES`].
///
/// Each is `(file name, ADL 1.4 source)`: the transfer of care summary
/// composition the template specialises, and the problem or diagnosis
/// evaluation and the procedure action its sections hold.
///
/// `scripts/vendor/ckm-discharge.sh` fetches them at the CKM mirror commit
/// `docs/VERSIONS.md` pins, and `PROVENANCE.md` beside them records their
/// source and licence.
pub const CKM_DISCHARGE_ARCHETYPES: [(&str, &str); 3] = [
    ckm_discharge!("openEHR-EHR-COMPOSITION.transfer_summary.v1.adl"),
    ckm_discharge!("openEHR-EHR-EVALUATION.problem_diagnosis.v1.adl"),
    ckm_discharge!("openEHR-EHR-ACTION.procedure.v1.adl"),
];

/// The CKM archetypes the patient summary template adds to the medication set.
///
/// Each is `(file name, ADL 1.4 source)` from the vendored trees of
/// [`CKM_DISCHARGE_ARCHETYPES`] and [`CKM_LIBRARY_ARCHETYPES`]: the problem or
/// diagnosis evaluation and its qualifier, the adverse reaction risk
/// evaluation, the procedure action and the medical device summary evaluation that
/// [`FERROBRIDGE_PATIENT_SUMMARY_TEMPLATE`]'s problem list, allergies and
/// intolerances, history of procedures and medical devices sections hold.
pub const CKM_PATIENT_SUMMARY_ARCHETYPES: [(&str, &str); 5] = [
    ckm_discharge!("openEHR-EHR-EVALUATION.problem_diagnosis.v1.adl"),
    ckm_library!("openEHR-EHR-CLUSTER.problem_qualifier.v2.adl"),
    ckm_library!("openEHR-EHR-EVALUATION.adverse_reaction_risk.v2.adl"),
    ckm_discharge!("openEHR-EHR-ACTION.procedure.v1.adl"),
    ckm_library!("openEHR-EHR-EVALUATION.device_summary.v0.adl"),
];

/// One FerroBRIDGE library template as `(template identifier, source)`.
macro_rules! library_template {
    ($slug:literal) => {
        (
            concat!(
                "openEHR-EHR-COMPOSITION.ferrobridge_library_",
                $slug,
                ".v1.0.0"
            ),
            include_str!(concat!(
                "../fixtures/adl2/library/ferrobridge_library_",
                $slug,
                ".adlt"
            )),
        )
    };
}

/// FerroBRIDGE's ADL 2 templates for the FHIRconnect mapping library's
/// model mappings, as `(template identifier, source)`.
///
/// Each is rooted at a composition archetype a library model maps, at-coded
/// with the ADL 1.4 codes of [`CKM_LIBRARY_ARCHETYPES`],
/// [`CKM_HIGHMED_ARCHETYPES`] and [`CKM_MEDICATION_ARCHETYPES`]: the report
/// holds the gender evaluation with the device cluster in its open protocol
/// slot, the health summary holds an ad hoc section with the absence and
/// global exclusion evaluations, and the report result, medication list,
/// encounter and person compositions each hold the gender evaluation; the
/// clusters template holds the clusters that FerroBRIDGE models slot, and
/// the IPS entries template holds the adverse reaction risk evaluation with
/// its reaction event cluster and the problem diagnosis evaluation with the
/// clinical evidence cluster, from [`CKM_DISCHARGE_ARCHETYPES`] too, and
/// the medication action template holds the medication action with the
/// medication cluster and the dosage cluster in its slots, and the
/// medication statement template holds the medication statement with the
/// medication, dosage and non-daily timing clusters, the dosage holding the
/// daily timing cluster; the patient template holds the person data entry
/// with the person cluster (and its name, address and organisation
/// clusters), the death details and birth data clusters, and the insurance
/// entry, and the case template the local
/// institution episode with its location cluster; the diagnosis template
/// holds the problem diagnosis with its body site, status and multiple
/// coding clusters, and the laboratory template the laboratory result with
/// its specimen and analyte clusters, the service request, the vital status
/// and the informed consent. A suite builds the ADL 2 operational templates
/// at test time.
pub const FERROBRIDGE_LIBRARY_TEMPLATES: [(&str, &str); 14] = [
    library_template!("report"),
    library_template!("report_result"),
    library_template!("medication_list"),
    library_template!("encounter"),
    library_template!("person"),
    library_template!("health_summary"),
    library_template!("clusters"),
    library_template!("ips_entries"),
    library_template!("medication_action"),
    library_template!("medication_statement"),
    library_template!("patient"),
    library_template!("case"),
    library_template!("diagnosis"),
    library_template!("laboratory"),
];

/// The twenty-five international CKM archetypes of the library templates.
///
/// They are the report, report result and medication list compositions, the
/// absence, global exclusion, gender and adverse reaction risk evaluations,
/// the medical device summary evaluation the patient summary template holds,
/// the medication statement and laboratory test result observations, the
/// service request instruction, the informed consent action, and the device,
/// case identification, adverse reaction event, clinical evidence, non-daily
/// timing, person, address, structured name, anatomical location, problem
/// qualifier, laboratory analyte and specimen clusters of
/// [`FERROBRIDGE_LIBRARY_TEMPLATES`], and the
/// organisation cluster the imaging service slot of
/// [`FERROBRIDGE_IMAGING_TEMPLATE`] holds.
///
/// `scripts/vendor/ckm-library.sh` fetches them at the CKM mirror commit
/// `docs/VERSIONS.md` pins, and `PROVENANCE.md` beside them records their
/// source and licence.
pub const CKM_LIBRARY_ARCHETYPES: [(&str, &str); 25] = [
    ckm_library!("openEHR-EHR-COMPOSITION.report.v1.adl"),
    ckm_library!("openEHR-EHR-COMPOSITION.report-result.v1.adl"),
    ckm_library!("openEHR-EHR-COMPOSITION.medication_list.v1.adl"),
    ckm_library!("openEHR-EHR-EVALUATION.absence.v2.adl"),
    ckm_library!("openEHR-EHR-EVALUATION.exclusion_global.v1.adl"),
    ckm_library!("openEHR-EHR-EVALUATION.gender.v1.adl"),
    ckm_library!("openEHR-EHR-EVALUATION.adverse_reaction_risk.v2.adl"),
    ckm_library!("openEHR-EHR-EVALUATION.device_summary.v0.adl"),
    ckm_library!("openEHR-EHR-CLUSTER.device.v1.adl"),
    ckm_library!("openEHR-EHR-CLUSTER.case_identification.v0.adl"),
    ckm_library!("openEHR-EHR-CLUSTER.adverse_reaction_event.v1.adl"),
    ckm_library!("openEHR-EHR-CLUSTER.clinical_evidence.v1.adl"),
    ckm_library!("openEHR-EHR-CLUSTER.organisation.v1.adl"),
    ckm_library!("openEHR-EHR-OBSERVATION.medication_statement.v0.adl"),
    ckm_library!("openEHR-EHR-CLUSTER.timing_nondaily.v1.adl"),
    ckm_library!("openEHR-EHR-CLUSTER.person.v1.adl"),
    ckm_library!("openEHR-EHR-CLUSTER.address.v1.adl"),
    ckm_library!("openEHR-EHR-CLUSTER.structured_name.v1.adl"),
    ckm_library!("openEHR-EHR-CLUSTER.anatomical_location.v1.adl"),
    ckm_library!("openEHR-EHR-CLUSTER.problem_qualifier.v2.adl"),
    ckm_library!("openEHR-EHR-CLUSTER.laboratory_test_analyte.v1.adl"),
    ckm_library!("openEHR-EHR-CLUSTER.specimen.v1.adl"),
    ckm_library!("openEHR-EHR-INSTRUCTION.service_request.v1.adl"),
    ckm_library!("openEHR-EHR-OBSERVATION.laboratory_test_result.v1.adl"),
    ckm_library!("openEHR-EHR-ACTION.informed_consent.v0.adl"),
];

/// The fifteen published `HiGHmed` CKM archetypes of the library templates.
///
/// They are the encounter (`fall`) and person compositions, the person data,
/// insurance and local institution episode entries, the vital status evaluation, and
/// the entry category, FHIR identifier, medication status, observation
/// status, organization, death details, birth data, location and ICD-10-GM
/// multiple coding clusters of
/// [`FERROBRIDGE_LIBRARY_TEMPLATES`].
///
/// `scripts/vendor/ckm-highmed.sh` fetches them at the German CKM mirror
/// commit `docs/VERSIONS.md` pins, and `PROVENANCE.md` beside them records
/// their source and each archetype's own licence, and the licence the person
/// data entry, which states none, is vendored under.
pub const CKM_HIGHMED_ARCHETYPES: [(&str, &str); 15] = [
    (
        "openEHR-EHR-COMPOSITION.fall.v1.adl",
        include_str!("../fixtures/ckm/highmed/openEHR-EHR-COMPOSITION.fall.v1.adl"),
    ),
    (
        "openEHR-EHR-COMPOSITION.person.v0.adl",
        include_str!("../fixtures/ckm/highmed/openEHR-EHR-COMPOSITION.person.v0.adl"),
    ),
    (
        "openEHR-EHR-CLUSTER.entry_category.v0.adl",
        include_str!("../fixtures/ckm/highmed/openEHR-EHR-CLUSTER.entry_category.v0.adl"),
    ),
    (
        "openEHR-EHR-CLUSTER.identifier_fhir.v0.adl",
        include_str!("../fixtures/ckm/highmed/openEHR-EHR-CLUSTER.identifier_fhir.v0.adl"),
    ),
    (
        "openEHR-EHR-CLUSTER.medication_status_fhir.v0.adl",
        include_str!("../fixtures/ckm/highmed/openEHR-EHR-CLUSTER.medication_status_fhir.v0.adl"),
    ),
    (
        "openEHR-EHR-CLUSTER.observation_status_fhir.v1.adl",
        include_str!("../fixtures/ckm/highmed/openEHR-EHR-CLUSTER.observation_status_fhir.v1.adl"),
    ),
    (
        "openEHR-EHR-CLUSTER.organization.v0.adl",
        include_str!("../fixtures/ckm/highmed/openEHR-EHR-CLUSTER.organization.v0.adl"),
    ),
    (
        "openEHR-EHR-ADMIN_ENTRY.versicherungsinformationen.v0.adl",
        include_str!(
            "../fixtures/ckm/highmed/openEHR-EHR-ADMIN_ENTRY.versicherungsinformationen.v0.adl"
        ),
    ),
    (
        "openEHR-EHR-ADMIN_ENTRY.episode_institution_local.v0.adl",
        include_str!(
            "../fixtures/ckm/highmed/openEHR-EHR-ADMIN_ENTRY.episode_institution_local.v0.adl"
        ),
    ),
    (
        "openEHR-EHR-CLUSTER.death_details.v1.adl",
        include_str!("../fixtures/ckm/highmed/openEHR-EHR-CLUSTER.death_details.v1.adl"),
    ),
    (
        "openEHR-EHR-CLUSTER.person_birth_data_iso.v0.adl",
        include_str!("../fixtures/ckm/highmed/openEHR-EHR-CLUSTER.person_birth_data_iso.v0.adl"),
    ),
    (
        "openEHR-EHR-CLUSTER.location.v1.adl",
        include_str!("../fixtures/ckm/highmed/openEHR-EHR-CLUSTER.location.v1.adl"),
    ),
    (
        "openEHR-EHR-CLUSTER.multiple_coding_icd10gm.v1.adl",
        include_str!("../fixtures/ckm/highmed/openEHR-EHR-CLUSTER.multiple_coding_icd10gm.v1.adl"),
    ),
    (
        "openEHR-EHR-EVALUATION.vital_status.v1.adl",
        include_str!("../fixtures/ckm/highmed/openEHR-EHR-EVALUATION.vital_status.v1.adl"),
    ),
    (
        "openEHR-EHR-ADMIN_ENTRY.person_data.v0.adl",
        include_str!("../fixtures/ckm/highmed/openEHR-EHR-ADMIN_ENTRY.person_data.v0.adl"),
    ),
];

/// A synthetic FLAT composition of [`KDS_PERSON_OPT`]: one person with a
/// name, the birth date `1984-03-17` and the administrative gender
/// `SYN-GENDER-F` of the synthetic `FB-GENDER` code system.
pub const KDS_PERSON_FLAT: &str = include_str!("../fixtures/composition/kds_person.flat.json");

/// A synthetic canonical COMPOSITION of
/// [`FERROBRIDGE_PATIENT_SUMMARY_TEMPLATE`].
///
/// It holds one medicine ordered in its medication summary section and one
/// vaccine administered in its immunisations section, coded
/// `SYN-MEDICINE-0001` and `SYN-VACCINE-0001` in the synthetic products code
/// system [`PATIENT_SUMMARY_PRODUCTS`], and one problem, one allergy, one
/// procedure and one implanted device in their sections, coded in SNOMED CT:
/// 38341003, 764146007, 80146002 and 14106009.
pub const FERROBRIDGE_PATIENT_SUMMARY_COMPOSITION: &str =
    include_str!("../fixtures/composition/ferrobridge_patient_summary.json");

/// The synthetic code system of the products
/// [`FERROBRIDGE_PATIENT_SUMMARY_COMPOSITION`] codes.
pub const PATIENT_SUMMARY_PRODUCTS: &str =
    "http://example.org/fhir/CodeSystem/ferrobridge-products";

/// A synthetic canonical COMPOSITION built against
/// [`MINIMAL_EVALUATION_OPT`].
pub const MINIMAL_EVALUATION_COMPOSITION: &str =
    include_str!("../fixtures/composition/minimal_evaluation.json");

/// The `DV_TEXT` value the one element of [`MINIMAL_EVALUATION_COMPOSITION`]
/// carries.
pub const MINIMAL_EVALUATION_NOTE: &str =
    "A synthetic note committed by the FerroBRIDGE end-to-end test";

/// A synthetic FHIR R4 `CodeSystem` with two concepts.
pub const TERM_SOURCE_CODE_SYSTEM: &str =
    include_str!("../fixtures/terminology/codesystem-source.json");

/// A synthetic FHIR R4 `CodeSystem` the concept map translates into.
pub const TERM_TARGET_CODE_SYSTEM: &str =
    include_str!("../fixtures/terminology/codesystem-target.json");

/// A synthetic FHIR R4 `ValueSet` holding one of the two source concepts.
pub const TERM_VALUE_SET: &str = include_str!("../fixtures/terminology/valueset-members.json");

/// A synthetic FHIR R4 `ConceptMap` from the source system to the target one.
pub const TERM_CONCEPT_MAP: &str =
    include_str!("../fixtures/terminology/conceptmap-source-to-target.json");

/// The canonical URL of [`TERM_SOURCE_CODE_SYSTEM`].
pub const TERM_SOURCE_SYSTEM: &str = "http://example.org/fhir/CodeSystem/ferrobridge-source";

/// The canonical URL of [`TERM_TARGET_CODE_SYSTEM`].
pub const TERM_TARGET_SYSTEM: &str = "http://example.org/fhir/CodeSystem/ferrobridge-target";

/// The canonical URL of [`TERM_VALUE_SET`].
pub const TERM_VALUE_SET_URL: &str = "http://example.org/fhir/ValueSet/ferrobridge-members";

/// The canonical URL of [`TERM_CONCEPT_MAP`].
pub const TERM_CONCEPT_MAP_URL: &str =
    "http://example.org/fhir/ConceptMap/ferrobridge-source-to-target";

/// The source concept that is a value-set member and maps `equivalent`.
pub const TERM_MEMBER_CODE: &str = "alpha";

/// The display of [`TERM_MEMBER_CODE`].
pub const TERM_MEMBER_DISPLAY: &str = "Alpha finding";

/// The target code [`TERM_MEMBER_CODE`] maps to.
pub const TERM_MEMBER_TARGET_CODE: &str = "A1";

/// The source concept that is not a value-set member and maps `wider`.
pub const TERM_NON_MEMBER_CODE: &str = "beta";

/// A code no fixture defines, for the not-found cases.
pub const TERM_UNKNOWN_CODE: &str = "gamma";

/// A synthetic FHIR R4 `Condition`.
pub const R4_CONDITION: &str = include_str!("../fixtures/fhir/r4/condition.json");

/// [`R4_CONDITION`] with no status, for a mapping that gives a status no place:
/// a write that would lose one is refused.
pub const R4_CONDITION_PLAIN: &str = include_str!("../fixtures/fhir/r4/condition-plain.json");

/// A synthetic FHIR R4 `Condition` shaped like the MII Diagnose profile.
///
/// It claims the profile the `KDS_Diagnose` mappings compile against, codes
/// its diagnosis in the ICD-10-GM system with the Diagnosesicherheit
/// extension, dates its onset with a period whose start carries the
/// lebensphase extension, and carries the asserted-date extension, the two
/// status elements, a body site and a note. Every code and every other system
/// is invented under `http://example.org`.
pub const KDS_DIAGNOSE_CONDITION: &str =
    include_str!("../fixtures/fhir/r4/kds_diagnose_condition.json");

/// A synthetic FHIR R4 `Patient` shaped like the MII Person profile.
///
/// It claims the profile the `KDS_Person` mappings compile against, carries
/// one identifier in an invented system and one in the statutory insurance
/// system the published mappings match on, an official and a maiden name, a
/// gender, a birth date, a deceased flag and a managing organization by
/// display. Every name and number is invented.
pub const KDS_PERSON_PATIENT: &str = include_str!("../fixtures/fhir/r4/kds_person_patient.json");

/// A synthetic FHIR R4 `ServiceRequest` shaped like the MII laboratory
/// request profile, whose requester is a contained `Organization`.
///
/// It claims the profile the `KDS_Laborauftrag` mappings compile against and
/// the `laboratory` category and `completed` status their conditions match
/// on; the order code, the identifiers and the organisation's name are
/// invented under `http://example.org`.
pub const KDS_LABORAUFTRAG_SERVICE_REQUEST: &str =
    include_str!("../fixtures/fhir/r4/kds_laborauftrag_service_request.json");

/// A synthetic FHIR R4 `Observation`.
pub const R4_OBSERVATION: &str = include_str!("../fixtures/fhir/r4/observation.json");

/// FerroBRIDGE's ADL 2 imaging report template.
///
/// A report result `COMPOSITION` holding one
/// `OBSERVATION.imaging_exam_result.v1`, whose imaging service slot holds a
/// `CLUSTER.organisation.v1`, at-coded with the ADL 1.4 codes of
/// [`CKM_LIBRARY_ARCHETYPES`] and [`CKM_IMAGING_ARCHETYPES`]. A suite builds
/// the ADL 2 operational template from them at test time. The template
/// identifier is [`FERROBRIDGE_IMAGING_TEMPLATE_ID`].
pub const FERROBRIDGE_IMAGING_TEMPLATE: &str =
    include_str!("../../../crates/eehrxf/templates/ferrobridge_imaging_report.adlt");

/// The template identifier [`FERROBRIDGE_IMAGING_TEMPLATE`] declares.
pub const FERROBRIDGE_IMAGING_TEMPLATE_ID: &str =
    "openEHR-EHR-COMPOSITION.ferrobridge_imaging_report.v1.0.0";

/// The published CKM archetype of [`FERROBRIDGE_IMAGING_TEMPLATE`] beside the
/// report result composition of [`CKM_LIBRARY_ARCHETYPES`], as
/// `(file name, ADL 1.4 source)`.
///
/// `scripts/vendor/ckm-imaging.sh` fetches it at the CKM mirror commit
/// `docs/VERSIONS.md` pins, and `PROVENANCE.md` beside it records its source
/// and licence.
pub const CKM_IMAGING_ARCHETYPES: [(&str, &str); 1] = [ckm_imaging!(
    "openEHR-EHR-OBSERVATION.imaging_exam_result.v1.adl"
)];

/// FerroBRIDGE's ADL 2 medical test report template.
///
/// A report result `COMPOSITION` holding an `OBSERVATION.spirometry_result.v2`
/// or an `OBSERVATION.ecg_result.v1`, at-coded with the ADL 1.4 codes of
/// [`CKM_LIBRARY_ARCHETYPES`] and [`CKM_TEST_REPORT_ARCHETYPES`]. A suite
/// builds the ADL 2 operational template from them at test time. The template
/// identifier is [`FERROBRIDGE_TEST_REPORT_TEMPLATE_ID`].
pub const FERROBRIDGE_TEST_REPORT_TEMPLATE: &str =
    include_str!("../../../crates/eehrxf/templates/ferrobridge_test_report.adlt");

/// The template identifier [`FERROBRIDGE_TEST_REPORT_TEMPLATE`] declares.
pub const FERROBRIDGE_TEST_REPORT_TEMPLATE_ID: &str =
    "openEHR-EHR-COMPOSITION.ferrobridge_test_report.v1.0.0";

/// The published CKM archetypes of [`FERROBRIDGE_TEST_REPORT_TEMPLATE`] beside
/// the report result composition of [`CKM_LIBRARY_ARCHETYPES`], as
/// `(file name, ADL 1.4 source)`.
///
/// `scripts/vendor/ckm-test-report.sh` fetches them at the CKM mirror commit
/// `docs/VERSIONS.md` pins, and `PROVENANCE.md` beside them records their
/// source and licence.
pub const CKM_TEST_REPORT_ARCHETYPES: [(&str, &str); 2] = [
    ckm_test_report!("openEHR-EHR-OBSERVATION.ecg_result.v1.adl"),
    ckm_test_report!("openEHR-EHR-OBSERVATION.spirometry_result.v2.adl"),
];

/// FerroBRIDGE's ADL 2 EHDS record template.
///
/// An encounter `COMPOSITION` whose content holds, once per archetype, each
/// entry a draft `EEHRxF` Annex X data group takes from no other template:
/// `ACTION.medication.v1` for an immunisation, `OBSERVATION.body_weight.v2`
/// for a simple observation, and the alert, advance directive, body site,
/// care plan, pregnancy and travel entries. A suite builds the
/// ADL 2 operational template from it, [`CKM_MEDICATION_ARCHETYPES`] and
/// [`CKM_EHDS_ARCHETYPES`] at test time. The template identifier is
/// [`FERROBRIDGE_EHDS_RECORD_TEMPLATE_ID`].
pub const FERROBRIDGE_EHDS_RECORD_TEMPLATE: &str =
    include_str!("../../../crates/eehrxf/templates/ferrobridge_ehds_record.adlt");

/// The template identifier [`FERROBRIDGE_EHDS_RECORD_TEMPLATE`] declares.
pub const FERROBRIDGE_EHDS_RECORD_TEMPLATE_ID: &str =
    "openEHR-EHR-COMPOSITION.ferrobridge_ehds_record.v1.0.0";

/// FerroBRIDGE's ADL 2 EHDS medication administration template.
///
/// An encounter `COMPOSITION` holding the `ACTION.medication.v1` of a
/// medication administration, its amount slot filled with
/// `CLUSTER.dosage.v2` by a template overlay. A suite builds the ADL 2
/// operational template from it and [`CKM_MEDICATION_ARCHETYPES`] at test
/// time. The template identifier is
/// [`FERROBRIDGE_EHDS_ADMINISTRATION_TEMPLATE_ID`].
pub const FERROBRIDGE_EHDS_ADMINISTRATION_TEMPLATE: &str =
    include_str!("../../../crates/eehrxf/templates/ferrobridge_ehds_administration.adlt");

/// The template identifier [`FERROBRIDGE_EHDS_ADMINISTRATION_TEMPLATE`]
/// declares.
pub const FERROBRIDGE_EHDS_ADMINISTRATION_TEMPLATE_ID: &str =
    "openEHR-EHR-COMPOSITION.ferrobridge_ehds_administration.v1.0.0";

/// The published CKM archetypes [`FERROBRIDGE_EHDS_RECORD_TEMPLATE`] adds to
/// [`CKM_MEDICATION_ARCHETYPES`], as `(file name, ADL 1.4 source)`.
///
/// `scripts/vendor/ckm-ehds.sh` fetches them at the CKM mirror commit
/// `docs/VERSIONS.md` pins, and `PROVENANCE.md` beside them records their
/// source and licence. The problem diagnosis and the anatomical location
/// the template's body site places come from the discharge and library sets.
pub const CKM_EHDS_ARCHETYPES: [(&str, &str); 10] = [
    ckm_ehds!("openEHR-EHR-OBSERVATION.body_weight.v2.adl"),
    ckm_ehds!("openEHR-EHR-EVALUATION.precaution.v1.adl"),
    ckm_ehds!("openEHR-EHR-EVALUATION.advance_care_directive.v2.adl"),
    ckm_ehds!("openEHR-EHR-CLUSTER.media_file.v1.adl"),
    ckm_ehds!("openEHR-EHR-INSTRUCTION.care_plan_request.v0.adl"),
    ckm_ehds!("openEHR-EHR-OBSERVATION.pregnancy_assertion.v0.adl"),
    ckm_ehds!("openEHR-EHR-EVALUATION.obstetric_summary.v1.adl"),
    ckm_ehds!("openEHR-EHR-ADMIN_ENTRY.travel_event.v0.adl"),
    ckm_discharge!("openEHR-EHR-EVALUATION.problem_diagnosis.v1.adl"),
    ckm_library!("openEHR-EHR-CLUSTER.anatomical_location.v1.adl"),
];

#[cfg(test)]
mod tests {
    use super::{
        MINIMAL_EVALUATION_COMPOSITION, MINIMAL_EVALUATION_NOTE, MINIMAL_EVALUATION_OPT,
        MINIMAL_EVALUATION_TEMPLATE_ID, R4_CONDITION, R4_CONDITION_PLAIN, R4_OBSERVATION,
    };

    /// The code systems the R4 required bindings of the two `Condition`
    /// status elements admit.
    ///
    /// `Condition.clinicalStatus` and `Condition.verificationStatus` bind at
    /// strength `required` to `ValueSet/condition-clinical` and
    /// `ValueSet/condition-ver-status` (`StructureDefinition-Condition`, R4),
    /// and each value set includes exactly the system below.
    const REQUIRED_BINDING_SYSTEMS: [&str; 2] = [
        "http://terminology.hl7.org/CodeSystem/condition-clinical",
        "http://terminology.hl7.org/CodeSystem/condition-ver-status",
    ];

    #[test]
    fn the_kds_condition_names_only_invented_codes_outside_the_matched_systems() {
        use super::KDS_DIAGNOSE_CONDITION;
        let matched = [
            "www.medizininformatik-initiative.de/fhir/core/modul-diagnose/StructureDefinition/Diagnose",
            "hl7.org/fhir/StructureDefinition/condition-assertedDate",
            "fhir.de/StructureDefinition/icd-10-gm-diagnosesicherheit",
            "fhir.de/CodeSystem/bfarm/icd-10-gm",
            "fhir.de/StructureDefinition/lebensphase",
        ];
        let bound: Vec<&str> = REQUIRED_BINDING_SYSTEMS
            .iter()
            .map(|system| system.trim_start_matches("http://"))
            .collect();
        for scheme in ["http://", "https://"] {
            for url in KDS_DIAGNOSE_CONDITION.split(scheme).skip(1) {
                assert!(
                    url.starts_with("example.org/")
                        || matched.iter().any(|system| url.starts_with(system))
                        || bound.iter().any(|system| url.starts_with(system)),
                    "the KDS Condition names a URL outside the matched systems: {url}"
                );
            }
        }
    }

    #[test]
    fn the_laboratory_template_declares_its_identifier_and_the_mapped_archetypes() {
        use super::{LABORATORY_REPORT_OPT, LABORATORY_REPORT_TEMPLATE_ID};
        let declared = format!("<template_id>\n    <value>{LABORATORY_REPORT_TEMPLATE_ID}</value>");
        assert!(LABORATORY_REPORT_OPT.contains(&declared));
        for archetype in [
            "openEHR-EHR-OBSERVATION.laboratory_test_result.v1",
            "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
            "openEHR-EHR-CLUSTER.specimen.v1",
        ] {
            assert!(
                LABORATORY_REPORT_OPT.contains(archetype),
                "the laboratory template does not slot {archetype}"
            );
        }
    }

    #[test]
    fn the_kds_template_declares_its_identifier() {
        use super::{KDS_DIAGNOSE_OPT, KDS_DIAGNOSE_TEMPLATE_ID};
        let declared = format!("<template_id>\n    <value>{KDS_DIAGNOSE_TEMPLATE_ID}</value>");
        assert!(
            KDS_DIAGNOSE_OPT.contains(&declared),
            "the vendored KDS template does not declare {KDS_DIAGNOSE_TEMPLATE_ID}"
        );
    }

    #[test]
    fn the_kds_person_template_declares_its_identifier() {
        use super::{KDS_PERSON_OPT, KDS_PERSON_TEMPLATE_ID};
        let declared = format!("<template_id>\n        <value>{KDS_PERSON_TEMPLATE_ID}</value>");
        assert!(
            KDS_PERSON_OPT.contains(&declared),
            "the vendored KDS person template does not declare {KDS_PERSON_TEMPLATE_ID}"
        );
    }

    #[test]
    fn the_composition_names_the_template_and_carries_the_note() {
        assert!(MINIMAL_EVALUATION_OPT.contains(MINIMAL_EVALUATION_TEMPLATE_ID));
        assert!(MINIMAL_EVALUATION_COMPOSITION.contains(MINIMAL_EVALUATION_TEMPLATE_ID));
        assert!(MINIMAL_EVALUATION_COMPOSITION.contains(MINIMAL_EVALUATION_NOTE));
    }

    #[test]
    fn the_terminology_fixtures_name_their_canonicals_and_codes() {
        use super::{
            TERM_CONCEPT_MAP, TERM_CONCEPT_MAP_URL, TERM_MEMBER_CODE, TERM_MEMBER_DISPLAY,
            TERM_MEMBER_TARGET_CODE, TERM_NON_MEMBER_CODE, TERM_SOURCE_CODE_SYSTEM,
            TERM_SOURCE_SYSTEM, TERM_TARGET_CODE_SYSTEM, TERM_TARGET_SYSTEM, TERM_UNKNOWN_CODE,
            TERM_VALUE_SET, TERM_VALUE_SET_URL,
        };
        assert!(TERM_SOURCE_CODE_SYSTEM.contains(TERM_SOURCE_SYSTEM));
        assert!(TERM_SOURCE_CODE_SYSTEM.contains(TERM_MEMBER_DISPLAY));
        assert!(TERM_TARGET_CODE_SYSTEM.contains(TERM_TARGET_SYSTEM));
        assert!(TERM_TARGET_CODE_SYSTEM.contains(TERM_MEMBER_TARGET_CODE));
        assert!(TERM_VALUE_SET.contains(TERM_VALUE_SET_URL));
        assert!(TERM_CONCEPT_MAP.contains(TERM_CONCEPT_MAP_URL));
        assert!(
            TERM_VALUE_SET.contains(TERM_MEMBER_CODE),
            "the member is not in the value set"
        );
        assert!(
            !TERM_VALUE_SET.contains(TERM_NON_MEMBER_CODE),
            "the non-member is in the value set"
        );
        for fixture in [
            TERM_SOURCE_CODE_SYSTEM,
            TERM_TARGET_CODE_SYSTEM,
            TERM_VALUE_SET,
            TERM_CONCEPT_MAP,
        ] {
            assert!(
                !fixture.contains(TERM_UNKNOWN_CODE),
                "a fixture defines the code the not-found cases rely on being absent"
            );
            for url in fixture.split("http://").skip(1) {
                assert!(
                    url.starts_with("example.org/"),
                    "a terminology fixture names a URL outside http://example.org"
                );
            }
        }
    }

    #[test]
    fn the_condition_names_the_required_binding_systems() {
        for system in REQUIRED_BINDING_SYSTEMS {
            assert!(
                R4_CONDITION.contains(system),
                "the synthetic Condition does not name {system}"
            );
        }
    }

    #[test]
    fn every_other_fhir_url_is_under_the_example_domain() {
        let bound: Vec<&str> = REQUIRED_BINDING_SYSTEMS
            .iter()
            .map(|system| system.trim_start_matches("http://"))
            .collect();
        for (name, resource) in [
            ("Condition", R4_CONDITION),
            ("Condition without a status", R4_CONDITION_PLAIN),
            ("Observation", R4_OBSERVATION),
        ] {
            for url in resource.split("http://").skip(1) {
                assert!(
                    url.starts_with("example.org/")
                        || bound.iter().any(|system| url.starts_with(system)),
                    "the synthetic {name} names a URL that is neither under \
                     http://example.org nor a system a required binding fixes"
                );
            }
        }
    }
}
