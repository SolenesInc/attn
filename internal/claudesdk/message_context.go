package claudesdk

type contextState struct{}

func onSystemCompactBoundary(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemStatus(s *State, m Message, to Effects) { s.yield(m, to) }
