package command

const CodeUsage = "usage"

type spec struct {
	needsSession      bool
	anyone            bool
	sessionFlag       bool
	runsWithoutDaemon bool
	caller            string
	sessionTarget     bool
	fixes             map[string]string
}
