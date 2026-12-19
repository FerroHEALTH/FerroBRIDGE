- `GET /operator/connections/{id}` answers today's calls to the CDR and
  the terminology server by operation, with their count, p95 latency,
  refused count and the lanes that made them; an ITS-REST call counts
  under its route template, so no identifier reaches the count.
  ferrobridge-term 0.38.1 reports each operation it sends to an
  `Observer`.
