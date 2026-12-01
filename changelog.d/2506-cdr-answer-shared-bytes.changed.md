- The CDR client keeps each answer's body once, as shared bytes, and reads it
  as an ITS-REST error body or RFC 9457 problem details only when a refusal
  or a caller asks. Every answer was copied into a new string, decoded twice
  as an error, and copied again for the caller, so a large AQL page cost two
  full copies and two full JSON parses beside the client's own decode.
