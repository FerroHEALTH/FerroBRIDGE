- The failures queue lists the text of each pending result on its own (`pending-text-not-stored`)
  and closes the entry when a later message brings a value for that result, or says that there will
  be none (OBX-11 `X`). Until then it stays open, whatever other text the laboratory sends. `GET /operator/failures` takes a
  `reason_code`, so one reason can be listed alone.
- A preliminary value is taken after a final part that came without a value. It was refused as
  `result-already-final`.
