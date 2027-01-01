- **Before the upgrade, decide the open entries about undone merges**, those with *Move to the right record*. What was stored for a patient whose number was given to the next one is no longer listed as the next
  patient's, and is not moved to their record. An entry of the lane `patient-record` offers a move only
  when the patient index had the two as one patient when the composition was stored. Any other entry says
  `number-of-another-patient-now` and asks a person to look whose it is, also for what an earlier release
  stored. The check counts these as `passed_on`, and an entry keeps its words when a move of it is refused. A move that
  stopped half way is judged again before it goes on. When the bridge does not know whose the composition is, it deletes
  nothing and asks a person to delete the wrong one in the CDR. An entry that a person closed stays closed when the first
  patient's next message changes the composition. A move that was made since 0.0.44 can have been wrong: see [Numbers that were given to the next patient](https://ferrobridge.eu/docs/operate/upgrades.html#numbers-that-were-given-to-the-next-patient-0052).
