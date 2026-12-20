- The console's Settings: General, Users and roles, Notifications and Logging draw the bridge's
  `general`, `notifications` and `logging` registers beside what the configuration file sets, and
  save each with the version it read, so a save over a newer version is refused.
- `ferrobridge-operator-api` holds the register documents as `registers`, which the bridge answers
  and its console reads.
