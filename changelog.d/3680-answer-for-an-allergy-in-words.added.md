- The failures queue shows the words of an allergy that came in words, and a person answers whether they name an
  allergen or say that there is no allergy. The words are read from the CDR for an account with the scope
  `user/AllergyIntolerance.r`, and are kept nowhere in the bridge. Words that name an allergen are asked about for no
  later patient, and the sender gets no warning for them any more. An entry on such words is closed by an answer and no
  longer by a dismissal. The operator API has `GET` and `POST /operator/failures/{id}/words` for it (#3680).
