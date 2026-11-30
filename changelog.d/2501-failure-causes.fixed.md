- A refusal of the outbound FHIR lane now keeps its cause. The endpoint's
  `OperationOutcome` and the facade's own mapping refusal reach the log and
  the parked event's cause as a bounded excerpt: at most eight issues, each
  with its severity, code and first expression or location, never the
  issue's `details` or `diagnostics`, and an expression holding a quoted
  literal withheld. A referenced resource the facade could not fetch keeps
  the client's error (without its URL) or the server's excerpt as the cause
  in place of a flattened message.
