- **A patient registered in FerroEHR is found through FerroBRIDGE.** The set `annex-x`
  mapped `openEHR-DEMOGRAPHIC-PERSON.patient.v1.0.0`, and FerroEHR has registered patients
  under `v3.0.0` since its `6.0.0-rc1`. So a read, an update, a summary or a clinical
  request that named such a patient answered `404`, and one of them made a whole search
  fail. FerroBRIDGE now writes `v3.0.0` and reads both, and a patient under `v1.0.0` moves
  to `v3.0.0` with their next update. An update that would drop a care relationship held
  inside such a person is refused by name. FerroEHR registers patients with numbers that have
  no type, and an update may send such a number back as it was read; a new one needs its type. A search leaves out a person under a definition
  it does not map and names them in its answer. This concerns v0.0.30 to v0.0.44, where the
  site set `[cdr] demographic = true`, which is off by default (#3257).
