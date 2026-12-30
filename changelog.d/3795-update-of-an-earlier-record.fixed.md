- **A visit that 0.0.43 or an earlier release stored can be updated over FHIR.** Its template has no place for the class
  of the visit, which R4 requires, so every update was refused with `422`. The class is left out now, the `SUBSETTED` tag of
  the answer names it, and the rest is stored. A visit that would still read as another class is refused with `422`. So is
  a visit that is still open, until it has an end. An element that R4 does not require is refused as well, and so is one
  that changes the meaning of the rest, such as a status (#3795).
- **A transaction whose content the CDR refuses is answered `422`, with the words of the CDR.** It was a `500`. When a
  record stands under an earlier template, the answer says under which version, at the `fullUrl` of its entry (#3794).
- **A visit or an administration of 0.0.43 or an earlier release says where its class or category is.** The record has it
  as the setting of care alone, and a read left it out without a word. The `SUBSETTED` tag now names the place,
  and an administration says it in a `note` too, since the outbound feed sends no tag. The feed sends the class of such a
  visit as unknown, without the place (#3807).
- **A record of a newer release says that it holds more.** A read, a search and `$tofhir` over an earlier version of the
  template name each place that only the later version has (#3790).
- **An outbound feed leaves no type out when a site has a mapping set of its own.** A set over an earlier version of a
  template that maps only some types kept the others from being sent (#3792).
- **The sign of a dispute is committed under the template of the report.** After a correction of a report from before
  0.0.48 the header still named the earlier template (#3793).
