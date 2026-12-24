// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What each R4 assertion of the reference suite requires, by the class and
//! the name it has in the suite's own test file.

use super::Expect::{Held, IntegerOrAbsent, Is, Row, TwoRows};
use super::Group;

/// Every assertion of the suite that applies.
pub(super) static GROUPS: [Group; 25] = [
    Group {
        class: "TestPersonMapLocal",
        input: "PATIENT_MALE",
        map: "PersonMapV4",
        code: None,
        tests: &[(
            "test_WHEN_patient_gender_is_male_SHOULD_produce_gender_concept_id_8507",
            Is("gender_concept_id", "8507"),
        )],
    },
    Group {
        class: "TestPersonMapLocal",
        input: "PATIENT_FEMALE",
        map: "PersonMapV4",
        code: None,
        tests: &[(
            "test_WHEN_patient_gender_is_female_SHOULD_produce_gender_concept_id_8532",
            Is("gender_concept_id", "8532"),
        )],
    },
    Group {
        class: "TestPersonMapLocal",
        input: "PATIENT_NO_GENDER",
        map: "PersonMapV4",
        code: None,
        tests: &[(
            "test_WHEN_patient_has_no_gender_SHOULD_produce_gender_concept_id_0",
            Is("gender_concept_id", "0"),
        )],
    },
    Group {
        class: "TestEncounterVisitMapLocal",
        input: "ENCOUNTER_AMB",
        map: "EncounterVisitMapV4",
        code: None,
        tests: &[
            (
                "test_WHEN_encounter_class_is_AMB_SHOULD_produce_visit_concept_id_9202",
                Is("visit_concept_id", "9202"),
            ),
            (
                "test_WHEN_encounter_is_transformed_SHOULD_produce_visit_type_concept_id",
                Held("visit_type_concept_id"),
            ),
        ],
    },
    Group {
        class: "TestEncounterVisitMapLocal",
        input: "ENCOUNTER_IMP",
        map: "EncounterVisitMapV4",
        code: None,
        tests: &[(
            "test_WHEN_encounter_class_is_IMP_SHOULD_produce_visit_concept_id_9201",
            Is("visit_concept_id", "9201"),
        )],
    },
    Group {
        class: "TestEncounterVisitMapLocal",
        input: "ENCOUNTER_WITH_PERIOD",
        map: "EncounterVisitMapV4",
        code: None,
        tests: &[
            (
                "test_WHEN_encounter_has_period_SHOULD_produce_visit_start_date",
                Held("visit_start_date"),
            ),
            (
                "test_WHEN_encounter_has_hospitalization_SHOULD_produce_discharged_to_source_value",
                Held("discharged_to_source_value"),
            ),
        ],
    },
    Group {
        class: "TestMeasurementMap",
        input: "OBSERVATION_LABORATORY",
        map: "MeasurementMapV4",
        code: None,
        tests: &[
            (
                "test_WHEN_observation_has_laboratory_category_SHOULD_not_error",
                Row,
            ),
            (
                "test_WHEN_observation_has_laboratory_category_SHOULD_have_measurement_id",
                Row,
            ),
        ],
    },
    Group {
        class: "TestPersonMapRaceEthnicity",
        input: "PATIENT_MALE",
        map: "PersonMapV4",
        code: None,
        tests: &[
            (
                "test_WHEN_patient_has_no_race_SHOULD_produce_race_concept_id_0",
                Is("race_concept_id", "0"),
            ),
            (
                "test_WHEN_patient_has_no_ethnicity_SHOULD_produce_ethnicity_concept_id_0",
                Is("ethnicity_concept_id", "0"),
            ),
        ],
    },
    Group {
        class: "TestPersonMapRaceEthnicity",
        input: "PATIENT_WHITE",
        map: "PersonMapV4",
        code: None,
        tests: &[(
            "test_WHEN_patient_has_white_race_SHOULD_produce_race_concept_id_8527",
            Is("race_concept_id", "8527"),
        )],
    },
    Group {
        class: "TestPersonMapRaceEthnicity",
        input: "PATIENT_HISPANIC",
        map: "PersonMapV4",
        code: None,
        tests: &[(
            "test_WHEN_patient_has_hispanic_ethnicity_SHOULD_produce_ethnicity_concept_id_38003563",
            Is("ethnicity_concept_id", "38003563"),
        )],
    },
    Group {
        class: "TestProcedureMap",
        input: "PROCEDURE_DATETIME",
        map: "ProcedureMapV4",
        code: None,
        tests: &[(
            "test_WHEN_procedure_has_performedDateTime_SHOULD_produce_procedure_date",
            Held("procedure_date"),
        )],
    },
    Group {
        class: "TestProcedureMap",
        input: "PROCEDURE_PERIOD",
        map: "ProcedureMapV4",
        code: None,
        tests: &[(
            "test_WHEN_procedure_has_performedPeriod_SHOULD_produce_procedure_date",
            Held("procedure_date"),
        )],
    },
    Group {
        class: "TestObservationMap",
        input: "OBSERVATION_SMOKING",
        map: "ObservationMapV4",
        code: None,
        tests: &[
            (
                "test_WHEN_observation_has_valueCodeableConcept_SHOULD_not_error",
                Row,
            ),
            (
                "test_WHEN_observation_has_valueCodeableConcept_SHOULD_have_observation_id",
                Row,
            ),
        ],
    },
    Group {
        class: "TestMeasurementMapUnit",
        input: "OBSERVATION_WITH_UNIT",
        map: "MeasurementMapV4",
        code: None,
        tests: &[
            (
                "test_WHEN_observation_has_unit_SHOULD_not_put_string_in_unit_concept_id",
                IntegerOrAbsent("unit_concept_id"),
            ),
            (
                "test_WHEN_observation_has_unit_kg_SHOULD_produce_unit_source_value_kg",
                Is("unit_source_value", "kg"),
            ),
        ],
    },
    Group {
        class: "TestSimpleVitalSignsMapUnit",
        input: "VITAL_SIGN_TEMPERATURE",
        map: "SimpleVitalSignsMapV4",
        code: None,
        tests: &[
            (
                "test_WHEN_vital_sign_has_unit_Cel_SHOULD_not_put_string_in_unit_concept_id",
                IntegerOrAbsent("unit_concept_id"),
            ),
            (
                "test_WHEN_vital_sign_has_unit_Cel_SHOULD_produce_unit_source_value_Cel",
                Is("unit_source_value", "Cel"),
            ),
        ],
    },
    Group {
        class: "TestSimpleVitalSignsMapUnit",
        input: "VITAL_SIGN_WEIGHT",
        map: "SimpleVitalSignsMapV4",
        code: None,
        tests: &[(
            "test_WHEN_vital_sign_has_unit_kg_SHOULD_produce_unit_source_value_kg",
            Is("unit_source_value", "kg"),
        )],
    },
    Group {
        class: "TestProcedureMapTypeConceptId",
        input: "PROCEDURE_WITH_DATETIME",
        map: "ProcedureMapV4",
        code: None,
        tests: &[
            (
                "test_WHEN_procedure_is_transformed_SHOULD_produce_procedure_type_concept_id",
                Held("procedure_type_concept_id"),
            ),
            (
                "test_WHEN_procedure_is_transformed_SHOULD_produce_procedure_type_concept_id_32817",
                Is("procedure_type_concept_id", "32817"),
            ),
        ],
    },
    Group {
        class: "TestSimpleVitalSignsMeasurementId",
        input: "VITAL_SIGN_TEMPERATURE",
        map: "SimpleVitalSignsMapV4",
        code: None,
        tests: &[(
            "test_WHEN_vital_sign_is_transformed_SHOULD_produce_measurement_id",
            Row,
        )],
    },
    Group {
        class: "TestSimpleVitalSignsConceptId",
        input: "VITAL_SIGN_TEMPERATURE",
        map: "SimpleVitalSignsMapV4",
        code: None,
        tests: &[
            (
                "test_WHEN_vital_sign_is_transformed_SHOULD_produce_measurement_concept_id",
                Held("measurement_concept_id"),
            ),
            (
                "test_WHEN_vital_sign_is_transformed_measurement_concept_id_SHOULD_be_numeric",
                Held("measurement_concept_id"),
            ),
            (
                "test_WHEN_vital_sign_is_transformed_SHOULD_produce_measurement_type_concept_id_32817",
                Is("measurement_type_concept_id", "32817"),
            ),
        ],
    },
    Group {
        class: "TestBloodPressureVitalSignsMap",
        input: "BLOOD_PRESSURE",
        map: "BloodPressureVitalSignsMapV4",
        code: Some("85354-9"),
        tests: &[
            (
                "test_WHEN_bp_panel_is_transformed_SHOULD_return_measurement",
                Row,
            ),
            (
                "test_WHEN_bp_panel_is_transformed_SHOULD_have_measurement_concept_id",
                Held("measurement_concept_id"),
            ),
            (
                "test_WHEN_bp_panel_is_transformed_SHOULD_have_measurement_type_concept_id_32817",
                Is("measurement_type_concept_id", "32817"),
            ),
            (
                "test_WHEN_bp_panel_is_transformed_SHOULD_have_measurement_id",
                Row,
            ),
        ],
    },
    Group {
        class: "TestBloodPressureSystolicMap",
        input: "BLOOD_PRESSURE",
        map: "BloodPressureVitalSignsMapV4",
        code: Some("8480-6"),
        tests: &[
            (
                "test_WHEN_bp_is_transformed_via_systolic_map_SHOULD_return_measurement",
                Row,
            ),
            (
                "test_WHEN_bp_is_transformed_via_systolic_map_SHOULD_have_concept_id_3004249",
                Is("measurement_concept_id", "3004249"),
            ),
            (
                "test_WHEN_bp_is_transformed_via_systolic_map_SHOULD_have_type_concept_id_32817",
                Is("measurement_type_concept_id", "32817"),
            ),
            (
                "test_WHEN_bp_is_transformed_via_systolic_map_SHOULD_have_value_120",
                Is("value_as_number", "120"),
            ),
            (
                "test_WHEN_bp_is_transformed_via_systolic_map_SHOULD_have_unit_mmHg",
                Is("unit_source_value", "mmHg"),
            ),
            (
                "test_WHEN_bp_is_transformed_via_systolic_map_unit_concept_id_SHOULD_be_absent_or_integer",
                IntegerOrAbsent("unit_concept_id"),
            ),
            (
                "test_WHEN_bp_is_transformed_via_systolic_map_SHOULD_have_measurement_id",
                Row,
            ),
            (
                "test_WHEN_systolic_and_diastolic_maps_applied_to_same_bp_SHOULD_produce_different_measurement_ids",
                TwoRows,
            ),
        ],
    },
    Group {
        class: "TestBloodPressureDiastolicMap",
        input: "BLOOD_PRESSURE",
        map: "BloodPressureVitalSignsMapV4",
        code: Some("8462-4"),
        tests: &[
            (
                "test_WHEN_bp_is_transformed_via_diastolic_map_SHOULD_return_measurement",
                Row,
            ),
            (
                "test_WHEN_bp_is_transformed_via_diastolic_map_SHOULD_have_concept_id_3012888",
                Is("measurement_concept_id", "3012888"),
            ),
            (
                "test_WHEN_bp_is_transformed_via_diastolic_map_SHOULD_have_type_concept_id_32817",
                Is("measurement_type_concept_id", "32817"),
            ),
            (
                "test_WHEN_bp_is_transformed_via_diastolic_map_SHOULD_have_value_80",
                Is("value_as_number", "80"),
            ),
            (
                "test_WHEN_bp_is_transformed_via_diastolic_map_SHOULD_have_unit_mmHg",
                Is("unit_source_value", "mmHg"),
            ),
            (
                "test_WHEN_bp_is_transformed_via_diastolic_map_unit_concept_id_SHOULD_be_absent_or_integer",
                IntegerOrAbsent("unit_concept_id"),
            ),
            (
                "test_WHEN_bp_is_transformed_via_diastolic_map_SHOULD_have_measurement_id",
                Row,
            ),
        ],
    },
    Group {
        class: "TestAllergyMap",
        input: "ALLERGY_PEANUT",
        map: "AllergyMapV4",
        code: None,
        tests: &[
            (
                "test_WHEN_allergy_is_transformed_SHOULD_not_return_operation_outcome",
                Row,
            ),
            (
                "test_WHEN_allergy_is_transformed_SHOULD_produce_observation_id",
                Row,
            ),
            (
                "test_WHEN_allergy_is_transformed_observation_id_SHOULD_be_numeric",
                Row,
            ),
            (
                "test_WHEN_allergy_is_transformed_SHOULD_produce_person_id",
                Is("person_id", "Patient/1"),
            ),
            (
                "test_WHEN_allergy_is_transformed_person_id_SHOULD_be_numeric",
                Is("person_id", "Patient/1"),
            ),
            (
                "test_WHEN_allergy_is_transformed_SHOULD_produce_visit_occurrence_id",
                Is("visit_occurrence_id", "Encounter/101"),
            ),
            (
                "test_WHEN_allergy_is_transformed_SHOULD_produce_observation_date",
                Held("observation_date"),
            ),
            (
                "test_WHEN_allergy_is_transformed_person_id_SHOULD_match_patient_reference",
                Is("person_id", "Patient/1"),
            ),
        ],
    },
    Group {
        class: "TestMedicationStatementMap",
        input: "MEDICATION_ASPIRIN",
        map: "MedicationMapV4",
        code: None,
        tests: &[
            (
                "test_WHEN_medication_is_transformed_SHOULD_not_return_operation_outcome",
                Row,
            ),
            (
                "test_WHEN_medication_is_transformed_SHOULD_produce_drug_exposure_id",
                Row,
            ),
            (
                "test_WHEN_medication_is_transformed_drug_exposure_id_SHOULD_be_numeric",
                Row,
            ),
            (
                "test_WHEN_medication_is_transformed_SHOULD_produce_person_id",
                Is("person_id", "Patient/1"),
            ),
            (
                "test_WHEN_medication_is_transformed_person_id_SHOULD_be_numeric",
                Is("person_id", "Patient/1"),
            ),
            (
                "test_WHEN_medication_is_transformed_SHOULD_produce_start_date",
                Held("drug_exposure_start_date"),
            ),
            (
                "test_WHEN_medication_is_transformed_SHOULD_produce_drug_concept_id",
                Held("drug_concept_id"),
            ),
            (
                "test_WHEN_medication_is_transformed_SHOULD_have_drug_source_value",
                Is("drug_source_value", "1191"),
            ),
        ],
    },
    Group {
        class: "TestConditionMap",
        input: "CONDITION_FEVER",
        map: "ConditionMapV4",
        code: None,
        tests: &[
            (
                "test_WHEN_condition_transformed_SHOULD_return_condition_occurrence",
                Row,
            ),
            (
                "test_WHEN_condition_transformed_SHOULD_have_condition_concept_id",
                Held("condition_concept_id"),
            ),
            (
                "test_WHEN_condition_transformed_SHOULD_have_start_date",
                Held("condition_start_date"),
            ),
            (
                "test_WHEN_condition_transformed_SHOULD_have_type_concept_id_32817",
                Is("condition_type_concept_id", "32817"),
            ),
        ],
    },
];
