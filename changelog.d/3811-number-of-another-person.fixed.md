- **A number that was given to somebody else no longer leads to the record of the first patient.** The bridge
  asks the patient index who has the number (IHE ITI-78) before it stores anything. When the given name and the
  birth date are both different, an HL7 v2 message is answered `AE` at PID-3, a registration waits in the failures queue
  and a FHIR write that carries its `Patient` is answered `409`. One difference alone is stored, and the HL7 v2 sender gets a
  warning. **Before the upgrade, give the bridge the right to search patients in the patient index:** without it
  nothing is stored. One refused patient (`AE`) can stop the whole line of an interface engine: set it to send the next message (#3811).
- **A patient index that does not offer ITI-78 needs `offers_patient_search = false`** under `[identity_source]`. The bridge then
  stores as 0.0.49 did, and those patients are as unprotected as before. Readiness is `degraded` and the failures queue says so (#3811).
- **An operator can say that both are one patient,** with `POST /operator/failures/same-patient`. The registration is
  then applied, and an HL7 v2 message is taken when its sender sends it again, also as a new message. The history keeps who said it and
  why (#3811).
