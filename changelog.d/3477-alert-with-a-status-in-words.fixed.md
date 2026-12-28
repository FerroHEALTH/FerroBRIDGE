- An alert whose status is in words, or in a code of another terminology, now reaches a FHIR client. It was left out
  of a search. It has no `status` code, and the words of the record stand in an extension and in the narrative
  (#3477).
- The narrative of an alert the record calls refuted says so. Its `status` is `inactive`, as for one that is over
  (#3477).
