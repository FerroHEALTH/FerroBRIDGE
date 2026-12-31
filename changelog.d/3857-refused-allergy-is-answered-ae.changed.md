- **An HL7 v2 message is answered `AE`, no longer `AA`, when the CDR refuses an allergy in it or its change, or has no template for it.** The
  visit and the other allergies are stored all the same, and the first `ERR` names the allergy that is not, by its place and set
  id. Ask the sender whether it still holds, put the cause right and send the same message again: it stores what is missing, and nothing twice. It stores that in the record of the first delivery, or in the one that was merged into, and is answered `AE` when the patient number names another record now. Set your interface
  engine so that one `AE` does not stop the messages behind it.
