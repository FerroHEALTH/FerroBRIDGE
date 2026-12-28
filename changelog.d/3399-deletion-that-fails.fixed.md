- A corrected value reaches the other FHIR server also when that server answers a deletion in the same event with a
  `5xx`. The outgoing lane stayed at that event and the corrected value waited with it. The deletion is tried again and
  then set aside for a person, by the name of the resource that stays there. A server that is down as a whole, or that
  can be read but not written during maintenance, still leaves the event to be sent again (#3399).
