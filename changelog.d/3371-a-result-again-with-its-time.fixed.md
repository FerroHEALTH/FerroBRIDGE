- **A final HL7 v2 result that comes again with its time is stored once.** A result without any time,
  sent again with the same value and now a time (OBX-14, OBR-7 or SPM-17), stood beside the first as
  a second final result. The time now takes its place in a new version of the report, and the `AA`
  warns the sender that it was taken as the earlier one. A time more than 15 minutes after the first
  message is another measurement, such as a second negative troponin, and stays a report of its own.
  A message that holds only a part of that report, or leaves out a comment, a range, a flag or a
  method of it, is answered `AE` and the first report stays. When it also brings a new result, it is
  stored as a report of its own, with a warning. Another value, specimen, device or conclusion is a
  result of its own, as before (#3371)
