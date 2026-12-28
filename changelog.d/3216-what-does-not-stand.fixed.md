- `$toopenehr` no longer stores an observation, an alert, a device statement or an advance directive as one that
  stands when its status says something else, such as `entered-in-error`, and the mapping has no place for that. It
  answers `422` and names the element, as it did for a medicine and a diagnosis. The same holds for an illness or an
  allergy that is over, and for a status in words alone (#3216).
- A received discharge report stores the `clinicalStatus` of a diagnosis, so one that is resolved, inactive or in
  remission no longer reads as one that is there now (#3216).
- A received prescription or dispense names each element that is not stored, in the outcome and in the feeder audit
  of the composition (#3216).
