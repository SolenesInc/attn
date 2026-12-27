package pty

import "time"

type Source string

const (
	SourceWorkerInfo    Source = "worker_info"
	SourceHeartbeat     Source = "heartbeat"
	SourceProgramStatus Source = "program_status"
)

type Observation struct {
	Source Source
	Claim  string
	Detail string
	At     time.Time
}
