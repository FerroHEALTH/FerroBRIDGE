- The bridge and its console can read the secret files of the quickstart on
  Linux. The commands made them as `0600`, which the containers (uid 65532)
  could not open once a lane was on. They are now `0644` in a `./secrets`
  directory only you can open (`0700`). For files you already have, run
  `chmod 700 secrets && chmod 644 secrets/*`.
