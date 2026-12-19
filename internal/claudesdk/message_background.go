package claudesdk

func onSystemBackgroundTasksChanged(s *State, m Message, to Effects) {
	s.replaceTasks(m)
	s.yield(m, to)
}

func onSystemTaskNotification(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemTaskProgress(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemTaskStarted(s *State, m Message, to Effects) {
	s.startTask(m)
	s.yield(m, to)
}

func onSystemTaskUpdated(s *State, m Message, to Effects) { s.yield(m, to) }
