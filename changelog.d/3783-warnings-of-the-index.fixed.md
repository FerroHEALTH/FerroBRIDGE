- **An operator sees what the patient index warns of when it takes a patient** (#3783). The bridge dropped these warnings, so
  nobody heard that a number may be of another patient. They are kept with the patient, by kind and without a value, and
  shown on the page Failures, Patients of the console and by `GET /operator/patients-to-look-at`. A patient whose given name or
  birth date differs from what the index had is listed there too, since that can mean a mistyped number or one given to
  somebody else. The registration is applied as before, and nothing is added to the failures queue.
