- The HL7 Europe Patient Summary form of `eehrxf` 0.72.0 writes the draft
  EEHRxF Annex IV past problems: each problem or diagnosis of the patient
  summary template's new "Past problems" section becomes a `Condition` entry
  of a section coded LOINC 11348-0 with its generated narrative, under the
  open section slicing of `composition-eu-eps` 1.0.0-ballot. `SLOTS` gains
  `PAST_PROBLEMS`, so it now holds 18 slots.
