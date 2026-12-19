package claudesdk

func initAgentProgressSummaries(o *Options) (any, bool) {
	v, ok := o.AgentProgressSummaries.Get()
	return v, ok
}

func initPerTaskStopAffordance(o *Options) (any, bool) {
	v, ok := o.PerTaskStopAffordance.Get()
	return v, ok
}
