- **A reference range in words no longer reads as the result.** A result "Positive" whose range is only the text
  "Negative" (`Observation.referenceRange.text`) was stored with the bare comment "Negative", which looks like the result
  or like a correction of it, and it came back over FHIR as a note. The comment now says what it is, "Reference range:
  Negative", and comes back as the reference range. A range that is another than the normal one, or is for a group, says so
  too. A comment of the laboratory stays a comment of its own. This holds for received documents, `$toopenehr` and the FHIR
  facade; a result over HL7 v2 already had its range under a name of its own. What v0.0.44 to v0.0.47 stored is not changed.
  You recognise it in a composition of the template `KDS_Laborbericht` or `ferrobridge_laborbericht.v1.0.0`: a comment of a
  result (`at0003` of `openEHR-EHR-CLUSTER.laboratory_test_analyte.v1`) that holds only a value such as "Negative" or "< 5".
  Compare it with the report the laboratory sent, and send that report again to correct the record.
