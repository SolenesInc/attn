package launchcontract

type PreparedLaunchAttempt struct {
	Executable string   `json:"executable"`
	Args       []string `json:"args"`
	Env        []string `json:"env"`
	CWD        string   `json:"cwd"`
	CleanupDir string   `json:"cleanup_dir,omitempty"`
	ShellPath  string   `json:"shell_path"`
}
