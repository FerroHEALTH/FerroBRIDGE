- **`POST /fhir/toopenehr?format=flat` takes no FHIR document any more and answers `422`.** A flat composition has no place
  to say what it does not hold, and it never holds the title, the date and the status of a document, so a lost allergy went
  unseen. Ask for `format=canonical`, or send the document to `$toopenehr`, whose answer names what is not stored. With
  `format=flat` that answer now says that you have to keep the document yourself.
