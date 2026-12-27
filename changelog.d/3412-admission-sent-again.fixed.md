- An admission (A01 or A04) that is sent again after a transfer no longer moves the patient
  back to the admission ward. The sender gets a warning at PV1-3 when the message names
  another place than the one the patient is at, and the message is listed as
  `visit-place-differs`. An admission that says it took place after the transfer (EVN-6 or
  a new PV1-44) still moves the patient, and so does the first A01 after an A04.
