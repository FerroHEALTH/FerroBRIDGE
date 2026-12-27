- **A message that waits for an earlier one says for which.** The answer
  `an-earlier-message-is-not-finished` names the earlier message by its sender and MSH-10, and the
  failures queue lists that message once, however many wait for it. If it never comes again,
  dismiss the entry: the next ones are stored when they are sent again, and the history of the
  entry says who dismissed it and why. Each document, vaccination or allergy that may stand twice
  for it is stored with a warning, and the queue lists its composition as `may-stand-twice`. A
  message the CDR never answers, however often it is sent, is listed too, as
  `an-earlier-message-gets-no-answer`.
- **Replicas no longer need equal clocks to agree when an earlier message is given up.** The state
  store says how long ago it came.
