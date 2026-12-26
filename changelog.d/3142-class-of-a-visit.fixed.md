- An outpatient visit sent over FHIR is no longer stored as primary medical care, and a visit in secondary
  care no longer goes out as an admission. The class of an `Encounter` and the category of a
  `MedicationAdministration` are stored as the sender coded them, in the "Contact type" of
  `EVALUATION.reason_for_encounter.v1`, where a visit from an ADT message has its class too, and come back
  the same. The setting of such a record is 238 "other care". A visit with no class goes out as `HH` or
  `EMER` when its setting is home or emergency care, and otherwise with a data absent reason (#3142).
- **To do for a site that loads the templates by hand:** load
  `openEHR-EHR-COMPOSITION.ferrobridge_ehds_administration.v1.1.0` beside `v1.0.0`, and the `v1.1.0` of
  `ferrobridge_ehds_record`, or turn on `[mappings] store_templates`. Records under `v1.0.0` stay, and are
  found and read. **To check:** a visit or an administration that an earlier release stored over FHIR has
  the setting 228 or 232 made of its class, and goes out without a class or category now (#3142).
  **How to look:** ask the record with AQL for the compositions of the templates
  `openEHR-EHR-COMPOSITION.ferrobridge_ehds_record.v1.0.0` and `ferrobridge_ehds_administration.v1.0.0`
  whose `context/setting/defining_code/code_string` is 228 or 232, and send each visit again with its
  class.
