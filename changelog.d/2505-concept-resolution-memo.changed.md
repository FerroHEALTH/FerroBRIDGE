- The OMOP ETL looks each source code up in the vocabulary once per run: the
  first lookup of a `(vocabulary_id, concept_code)` reads every valid-flagged
  concept and `Maps to` row it can resolve through with each row's validity
  dates, and later lookups of that code, on any record date, decide from
  those rows without a query. Three hundred lookups of three codes now send
  four vocabulary queries where they sent four hundred. A run remembers at
  most 65,536 codes and resolves any further code by query.
  `omop_cdm::vocabulary::ConceptResolver::resolve_queries` reports the count.
