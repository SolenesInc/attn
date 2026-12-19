package claudesdk

type kindsState struct{}

func onActiveGoal(s *State, m Message, to Effects) { s.yield(m, to) }

func onConversationReset(s *State, m Message, to Effects) { s.yield(m, to) }

func onPromptSuggestion(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemControlRequestProgress(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemFilesPersisted(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemInformational(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemMemoryRecall(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemMirrorError(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemNotification(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemThinkingTokens(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemWorkerShuttingDown(s *State, m Message, to Effects) { s.yield(m, to) }

func onToolProgress(s *State, m Message, to Effects) { s.yield(m, to) }

func onToolUseSummary(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemUiInvalidate(s *State, m Message, to Effects) { s.yield(m, to) }
