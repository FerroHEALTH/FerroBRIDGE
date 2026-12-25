- An HL7 v2 message is no longer answered `AA` when content of it did not reach the record. In
  v0.0.4 to v0.0.43 the HL7 v2 face left out, without a word, whatever a site's own mapping
  reads through a `reference:` method, such as the name of a practitioner or a location. If your mapping has such a method, compare a stored composition with its message. Every reference of a message is now read from the
  message, and one that names nothing in it refuses the message (#3154).
- Before a message is stored, each of its results is held against the compositions. One that did
  not reach them refuses the whole message with `AE`, whatever the cause (#3154).
- A mapping that reads through a reference is refused when the engine was given no source to read
  it from. A FHIR report that refers to a result outside its Bundle is still stored, and the
  answer says that this result is not in the record (#3154).
