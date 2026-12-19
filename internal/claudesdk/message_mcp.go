package claudesdk

func onSystemElicitationComplete(s *State, m Message, to Effects) { s.yield(m, to) }
