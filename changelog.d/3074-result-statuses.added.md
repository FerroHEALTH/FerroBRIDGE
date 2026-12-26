- **A laboratory result is stored as what its status says, and one that is not final never
  reads as final.** A result that is not verified (OBX-11 `R`) or partial (`S`) is stored as
  Partial, `preliminary` in FHIR. One such result refused the whole message before, its final
  results too. A pending test (`I`) stands in its report as Registered until its result comes.
  A confirmed result (`V`) is final, and one with information added (`B`) is amended. The later
  final or corrected result takes the place of the earlier one. A report that calls itself
  final (OBR-25 `F`) while a result of it is not is stored as partial, and its sender is told.
  An open result that meets a final one changes nothing, and its sender is told that the final
  one still stands.
  - **At the upgrade:** run FerroTERM 0.8.5 or later, which carries the statuses HL7's own
    table map leaves out. With an older one a result with a status that HL7's map has, such as
    `F`, is stored as before, and one with `R`, `S`, `I`, `V` or `B` and a value is refused
    with `AE`. The log and the health report of the bridge name the missing map.
  - **With a mapping of your own:** a result that is not final is refused with `AE` when the
    mapping stores no status, since its value would read as final. This is new for `P` too, so
    map `Observation.status` before you upgrade (#3074).
