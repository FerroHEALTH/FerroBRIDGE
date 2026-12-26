- In a FHIRconnect mapping, a `followedBy` child that reads another element of the resource than
  its repeating parent now reads it for every occurrence. Before, a single element was left out
  and a repeating one was paired by its position. Coming out of openEHR such a child now writes its
  element, where the run stopped before (#3087).
