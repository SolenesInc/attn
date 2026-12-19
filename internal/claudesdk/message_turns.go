package claudesdk

func onAssistant(s *State, m Message, to Effects) { s.yield(m, to) }

func onResultErrorDuringExecution(s *State, m Message, to Effects) { s.resulted(m, to) }

func onResultErrorMaxBudgetUsd(s *State, m Message, to Effects) { s.resulted(m, to) }

func onResultErrorMaxStructuredOutputRetries(s *State, m Message, to Effects) { s.resulted(m, to) }

func onResultErrorMaxTurns(s *State, m Message, to Effects) { s.resulted(m, to) }

func onResultSuccess(s *State, m Message, to Effects) { s.resulted(m, to) }

func onStreamEvent(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemInit(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemLocalCommandOutput(s *State, m Message, to Effects) { s.yield(m, to) }

func onUser(s *State, m Message, to Effects) { s.yield(m, to) }

func onCommandLifecycle(s *State, m Message, to Effects) { s.yield(m, to) }
