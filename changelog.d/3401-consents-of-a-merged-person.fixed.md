- **A search for the consents of a merged person finds them in every record of theirs.**
  After two persons were merged, `GET Consent?patient=` answered the consents of one of the
  two records and did not say that there is another. A refusal the patient gave under the
  other number could so be missed. The answer now holds the consents of both, whichever
  pseudonym is asked with. When the patient index does not know the pseudonym, the answer
  says that another record cannot be ruled out. While the patient index does not answer, the
  search is refused, since one record would read as the whole (#3401).
