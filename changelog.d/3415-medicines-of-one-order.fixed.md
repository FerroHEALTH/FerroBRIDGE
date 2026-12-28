- Each medicine of an openEHR order that has several keeps its FHIR id when its dose is changed or it is stopped. The
  id was made of all the medicine held, so a client that syncs by id got a new resource and kept a stopped medicine as
  an active one. The id is now made of the medicine and the number of its order. **After the upgrade:** every id of
  such a medicine from before answers `404`, so clients search again; the upgrade page says more. Orders of one
  medicine keep their ids (#3415).
- The medicines of one order no longer share one `MedicationRequest.identifier`. The number of the order is in
  `groupIdentifier`, in a prescription and in a discharge report, and in `basedOn.identifier` of a
  `MedicationStatement`. A `groupIdentifier` that comes in with a prescription is stored and given back (#3415).
