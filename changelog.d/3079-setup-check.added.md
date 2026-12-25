- **server:** `ferrobridge check` asks the CDR, the patient index, the terminology server, the state
  store and the OMOP database of your configuration whether each has what the bridge needs, and says
  what to do for each thing that is missing. It changes nothing (#3079).
- **operator API:** a mapping file of a shipped set is named with its set, as in
  `shipped/hl7v2-laboratory/…`, so `GET /operator/state` says which sets are in use (#3079).
- **hl7v2:** the refusal of a result that names no clinician says how a device is named as the
  sender, whose results need none (#3079).
