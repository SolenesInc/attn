package claudesdk

func onSystemPermissionDenied(s *State, m Message, to Effects) { s.yield(m, to) }
