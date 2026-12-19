package claudesdk

func onSystemCommandsChanged(s *State, m Message, to Effects) { s.yield(m, to) }
