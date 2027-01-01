- While a person is asked whose a patient number is, a message that can be of the patient who has the
  number no longer closes the question about the other person: two children born on one day, or a father
  and a son of one name (#3903). Until now results of the second child then went into the first one's record.
  A result with the same given names in another order is held as well.
- A question about whose a patient number is stays open when its message is cleared after `[inbound] parked_body_retention`, as
  `number-still-in-question`, until an operator dismisses it (#3908). Until now the next message of the patient who has the number
  closed it, and results of the other person could then go into that patient's record.
