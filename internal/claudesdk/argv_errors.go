package claudesdk

func argvFallbackModel(o *Options) []string {
	model := o.FallbackModel.Or("")
	if model == "" {
		return nil
	}
	return []string{"--fallback-model=" + model}
}
