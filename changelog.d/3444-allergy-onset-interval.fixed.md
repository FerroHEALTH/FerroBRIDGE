- The onset of an allergy that the record holds as an interval of dates goes out as
  `onsetPeriod`. In a mapping, a `type` condition that names `DV_INTERVAL<T>` now
  holds for an interval of `T`; it never held before. An onset held as an interval
  of durations, or as an interval that leaves out one of its own bounds, has no form in
  FHIR: the allergy goes out without it, and it is named as not carried.
