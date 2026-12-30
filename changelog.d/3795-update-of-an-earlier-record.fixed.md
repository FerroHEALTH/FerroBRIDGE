- **A visit that 0.0.43 or an earlier release stored can be updated over FHIR.** Its template has no place for the class
  of the visit, which R4 requires, so every update was refused with `422`. The class is left out now, the answer says so,
  and the rest is stored. An element that R4 does not require is still refused by name, so nothing of it is lost without
  a word (#3795).
- **A transaction that is refused for the earlier template of a record names it.** The `422` says under which version the
  record stands, at the `fullUrl` of its entry (#3794).
- **A record of a newer release says that it holds more.** A read, a search and `$tofhir` over an earlier version of the
  template name each place that only the later version has (#3790).
- **An outbound feed leaves no type out when a site has a mapping set of its own.** A set over an earlier version of a
  template that maps only some types kept the others from being sent (#3792).
- **The sign of a dispute is committed under the template of the report.** After a correction of a report from before
  0.0.48 the header still named the earlier template (#3793).
