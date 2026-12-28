- A person answers in the console what an allergy that came in words says: it names an allergen, or it says that there
  is no allergy. The entry in the failures queue names the compositions and their EHR and never the words: read them in
  the application that shows the record. "There is no allergy" is taken once the allergy is deleted from the record. The
  answer holds for that patient, who is asked about no second time, and the sender gets no more warnings about it. Such
  an entry is closed by an answer and no longer by a dismissal. The operator API has
  `POST /operator/failures/{id}/answer` for it (#3680).
