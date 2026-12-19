package claudesdk

func onSystemHookProgress(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemHookResponse(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemHookStarted(s *State, m Message, to Effects) { s.yield(m, to) }
