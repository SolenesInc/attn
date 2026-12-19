package claudesdk

func initAskWhenAutoModeCannotCheck(o *Options) (any, bool) {
	ask, ok := o.AskWhenAutoModeCannotCheck.Get()
	return ask, ok
}

func initPlanModeInstructions(o *Options) (any, bool) {
	instructions, ok := o.PlanModeInstructions.Get()
	return instructions, ok
}
