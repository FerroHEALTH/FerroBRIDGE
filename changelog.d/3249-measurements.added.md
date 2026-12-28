- The report of an electrocardiogram and of a spirometry holds the measurements. Each global value of the ECG (rates, PR,
  QRS, QT, QTc with its algorithm, RR and the axes) and each finding is a result of its own, with its unit, its code
  and its time. So is each volume, flow, pressure and ratio of a spirometry, with the predicted value, the share of it
  and the kind of test beside it. A predicted value is never given as a normal range. A measurement is `final` only
  when a person has judged the test, and `preliminary` otherwise. The technical quality of an ECG, the remark of either
  test and the name of its event, such as one after a drug, stand in the `note` of each measurement (#3249).
- A measurement of a received ECG or spirometry report is stored only when it stands: one that was withdrawn, that is of
  another time than its report, or that is `preliminary` in a report a person concluded is left out, and the answer
  names it (#3249).
- What a received ECG or spirometry says in the `note` of a measurement, such as reversed leads or a drug that was given
  before, is stored in the comment of the event, each text once, and goes out again with every measurement of it. A
  measurement whose note has no words to store is left out and named (#3249).
- Two numbers of one code in one received ECG or spirometry report whose notes differ, such as an FEV1 before and one
  after a bronchodilator, are both left out and named, since the record has one comment for all of them. A write of
  such a report through the FHIR API is refused by name, as is one whose note has no words. Send a report for each
  moment (#3249).
- A percentage in the record goes out with the UCUM code `%` beside its unit, and a received one is read by its code
  first, so a program knows it for a percentage (#3249).
- A name that a mapping writes into the record is stored where the template is an ADL 2 one too; such a write was refused
  (#3249).
