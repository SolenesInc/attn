package claudesdk

func initTitle(o *Options) (any, bool) {
	title, ok := o.Title.Get()
	return title, ok
}
