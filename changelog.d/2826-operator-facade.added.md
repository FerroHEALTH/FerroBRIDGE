- `GET /operator/facade` answers the FHIR facade's requests per hour
  (reads and writes), today's total and refused, the p95 latency, the top
  refusals by status and `OperationOutcome` code, and the mappings that
  serve each resource type; `GET /operator/facade/security` answers
  today's requests and refusals per SMART scope with the number of clients.
