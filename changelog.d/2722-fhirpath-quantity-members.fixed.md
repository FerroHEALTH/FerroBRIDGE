- `ferrobridge-fhirpath`: a `System.Quantity` answers its `value` (a
  Decimal) and its `unit` (a String: the UCUM code, or the calendar keyword
  as the quantity's string form writes it), and any other member of one is an
  `EvalError::UnknownElement` (FHIRPath N1 §4.1.8). A quantity literal takes
  a value past the 32-bit Integer range, since its value is a Decimal (N1
  §4.1.8). Inside the equality of two complex values, a primitive child
  compares as an element, with its type, `id` and `extension`, so an
  extension on `family` or a `valueString` against a `valueCode` makes two
  values unequal (N1 §6.1.1, FHIR R4 fhirpath.html §2.9.1.2 and §2.9.1.5).
