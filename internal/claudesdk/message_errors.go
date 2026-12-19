package claudesdk

func onAuthStatus(s *State, m Message, to Effects) { s.yield(m, to) }

func onRateLimitEvent(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemApiRetry(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemModelRefusalFallback(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemModelRefusalNoFallback(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemSessionWritesLost(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemModelFallback(s *State, m Message, to Effects) { s.yield(m, to) }
