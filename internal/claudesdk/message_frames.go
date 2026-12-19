package claudesdk

func onControlRequest(s *State, m Message, to Effects) { s.inbound(m, to) }

func onControlResponse(s *State, m Message, to Effects) { s.matchResponse(m, to) }

func onKeepAlive(s *State, m Message, to Effects) {}

func onTranscriptMirror(s *State, m Message, to Effects) {}
