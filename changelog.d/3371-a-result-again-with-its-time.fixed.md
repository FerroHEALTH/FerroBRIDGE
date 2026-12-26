- **A final HL7 v2 result that comes again with its time is stored once.** A result without any time,
  sent again with the same value and now a time (OBX-14, OBR-7 or SPM-17), stood beside the first as
  a second final result. The time now takes its place in a new version of the report. A message that
  holds only a part of that report, or leaves out a comment, a range, a flag or a method of it, is answered `AE` and
  the first report stays. Another value, specimen, device or conclusion is a result of its own, as
  before (#3371)
