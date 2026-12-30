- **A number that was given to somebody else no longer leads to the record of the first patient.** The bridge
  asks the patient index who has the number (IHE ITI-78) before it stores anything. When the given name and the
  birth date are both different, an HL7 v2 message is answered `AE` at PID-3, a registration waits in the failures queue
  and a FHIR write that carries its `Patient` is answered `409`. One difference alone is stored, and the HL7 v2 sender gets a
  warning. **Before the upgrade, give the bridge the right to search patients in the patient index:** without it
  nothing is stored (#3811).
- **An operator can say that both are one patient,** with `POST /operator/failures/same-patient`. The registration is
  then applied, and an HL7 v2 message is taken when its sender sends it again. The history keeps who said it and
  why (#3811).
