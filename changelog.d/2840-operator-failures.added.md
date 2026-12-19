- The operator API keeps one failures queue in the state store: each
  composition an OMOP ETL run refused, each event a change-feed consumer
  parked and each work item the inbound engine parked, once per record,
  with its lane, reason, tries and history and never a clinical value.
  `GET /operator/failures` lists it by state, lane and mapping, and `GET
  /operator/failures/{id}` answers one failure with its history and the
  similar open ones. A retry or a dismissal goes through each failure's
  lane, assignment and notes change the queue alone, each action writes an
  audit line, and a later run that takes the record resolves its failure.
