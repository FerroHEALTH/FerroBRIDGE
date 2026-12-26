- **Each report of an HL7 v2 message names its own laboratory, facility and device.** The performing
  organisation (OBX-23), the ordering facility (ORC-21) and the device (OBX-18) were read from the
  first segment of the message, so with several orders in one message every report got the first
  one's. Each now comes from its own order and results, and one that names none takes none of
  another. An ordering facility of a later order that no route names is answered `AE` there. A record
  stored before keeps what it has, so look at messages with several orders (#3378)
- **A second laboratory in one report is told to the sender.** A report stands under the first performing
  organisation (OBX-23) its results name. For each other one the `AA` now carries a warning with every
  place that names it (#3378)
- **One warning for each other observer of a report.** A report of 40 results with two observers
  gave up to 40 `ERR` segments. It now gives one for each other person, and its ERR-2 repeats with
  every place. A time of an analysis (OBX-19) that is no time is told with a warning at its field.
  In `ferrobridge-hl7v2` 0.63.0 `ack::Error` has `locations` in the place of `location` (#3378)
