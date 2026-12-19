package claudesdk

func envClaudeCodeEnableSdkFileCheckpointing(o *Options, e *environ) {
	if o.EnableFileCheckpointing.Or(false) {
		e.set("CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING", "true")
	}
}
