- The MHD document listing and the patient summary no longer skip a
  composition when the CDR deletes one while they page through its answer.
  Both now start each page after the last row's version uid, as `etl run`
  does, in place of an `offset` a deletion shifted.
