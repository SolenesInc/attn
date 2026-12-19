package claudesdk

// argvFallbackModel gives the CLI the fallback model as one joined token; an empty one gives none, as the options
// sweep's fallbackModel#3 shows.
func argvFallbackModel(o *Options) []string {
	model := o.FallbackModel.Or("")
	if model == "" {
		return nil
	}
	return []string{"--fallback-model=" + model}
}
