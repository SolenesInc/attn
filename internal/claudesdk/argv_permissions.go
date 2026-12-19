package claudesdk

func argvPermissionPrompts(o *Options) []string {
	if prompts, ok := o.PermissionPrompts.Get(); ok {
		return []string{"--permission-prompts=" + prompts}
	}
	return nil
}

func argvAllowDangerouslySkipPermissions(o *Options) []string {
	if o.AllowDangerouslySkipPermissions.Or(false) {
		return []string{"--allow-dangerously-skip-permissions"}
	}
	return nil
}

func refusePermissions(o *Options) error {
	if name, _ := o.PermissionPromptToolName.Get(); o.CanUseTool != nil && name != "" {
		return &OptionError{Option: "canUseTool", Reason: "cannot be combined with permissionPromptToolName"}
	}
	return nil
}
