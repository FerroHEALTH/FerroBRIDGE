- A resource sent without its date no longer reads back with the moment the bridge received it. The
  time openEHR requires is still filled in with that moment, and the `feeder_audit` of the node that
  holds it names it as filled: the start of the composition, the origin of a history, the time of an
  event and the time of an action. An action or an event without a time no longer takes the start of
  the composition or the time of the event beside it. The FHIR answer, the patient summary,
  the OMOP load and the description of a document (MHD) leave such a time out, in a record of an
  earlier release too where its filled start shows it. An element FHIR or the patient summary
  requires says `unknown` in its place. A laboratory result says so too, since its profile requires
  the time. A stay sent on its own with an end and no start is refused, because the record would hold a
  stay that starts after it ended. A history whose origin a mapping states keeps that origin. A
  prescription, a procedure and a result whose profile requires the date are refused without it, and
  the refusal names the element. A search by date still compares the time the record holds, so it
  finds such a record by the moment of receipt.
- **To do for a site with `[etl.visits]`:** add `c/feeder_audit AS visit_audit` to the visit query,
  and no visit opens from a filled start, one of an earlier release included. `config check` and the
  report of a run warn while it is missing.
