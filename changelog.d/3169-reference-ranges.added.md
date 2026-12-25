- The range of a numeric laboratory result (OBX-7) is stored as the bounds of its value when the
  sender writes numbers, such as `3.5-5.6`, `<5` or `>60`, in the unit of the result. A range in any
  other form stays the text it was, and the message's counts name it as `text-range` (#3169).
