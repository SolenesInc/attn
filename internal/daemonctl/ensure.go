package daemonctl

import (
	"github.com/victorarias/attn/internal/stepclock"
)

const (
	readyFDEnv             = "ATTN_DAEMON_READY_FD"
	harnessWSListenerFDEnv = "ATTN_HARNESS_WS_LISTENER_FD"
)

const (
	HealthTimer  stepclock.Name = "daemonctl-health"
	StartupTimer stepclock.Name = "daemonctl-startup"
)
