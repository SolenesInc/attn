package claudesdk

func onSystemPluginInstall(s *State, m Message, to Effects) { s.yield(m, to) }
