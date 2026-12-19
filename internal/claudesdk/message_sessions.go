package claudesdk

func onSystemSessionTitleChanged(s *State, m Message, to Effects) { s.yield(m, to) }
