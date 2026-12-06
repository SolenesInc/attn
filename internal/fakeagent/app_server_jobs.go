package fakeagent

import (
	"encoding/json"
	"fmt"
)

const (
	methodHoldRun  = "hold_run"
	methodStartJob = "start_job"
)

// ServerJob is a background job of a conversation. The timeline's state lists it while it works; Ended is how it
// ended, StoppedBy the author who stopped it, and MovedBy the author whose conversation/background made it.
type ServerJob struct {
	ID        string `json:"id"`
	By        string `json:"by"`
	Kind      string `json:"kind"`
	Title     string `json:"title"`
	Call      string `json:"call"`
	Ended     string `json:"ended,omitempty"`
	StoppedBy string `json:"stoppedBy,omitempty"`
	MovedBy   string `json:"movedBy,omitempty"`
}

type serverHolding struct {
	call  string
	title string
	stays string
}

func (s *appServer) jobsStateLocked(conversation string) []map[string]any {
	jobs := []map[string]any{}
	if conv := s.convs[conversation]; conv != nil {
		for _, job := range conv.Jobs {
			if job.Ended == "" {
				jobs = append(jobs, map[string]any{"id": job.ID, "by": job.By, "kind": job.Kind, "title": job.Title, "call": job.Call})
			}
		}
	}
	return jobs
}

func (s *appServer) jobsKeyLocked(conversation string) string {
	raw, _ := json.Marshal(s.jobsStateLocked(conversation))
	return string(raw)
}

func (s *appServer) startJobLocked(conv *ServerConversation, job ServerJob) ServerJob {
	conv.jobsStarted++
	job.ID = itoa(conv.jobsStarted)
	if job.By == "" {
		job.By = "sigma"
	}
	if job.Kind == "" {
		job.Kind = "command"
	}
	conv.Jobs = append(conv.Jobs, job)
	return job
}

func (s *appServer) backgroundLocked(conv *ServerConversation, author ServerAuthor) map[string]any {
	moved, held := []map[string]string{}, []map[string]string{}
	var stay []serverHolding
	for _, holding := range conv.holding {
		if holding.stays != "" {
			held = append(held, map[string]string{"call": holding.call, "reason": holding.stays})
			stay = append(stay, holding)
			continue
		}
		job := s.startJobLocked(conv, ServerJob{Title: holding.title, Call: holding.call, MovedBy: author.ID})
		moved = append(moved, map[string]string{"call": holding.call, "job": job.ID})
	}
	conv.holding = stay
	if len(moved) > 0 {
		s.pushTimelinesLocked(conv.ID)
	}
	return map[string]any{"moved": moved, "held": held}
}

func (s *appServer) stopJobLocked(c *appServerConn, id uint64, conv *ServerConversation, job string, author ServerAuthor) (any, string) {
	for i := range conv.Jobs {
		found := &conv.Jobs[i]
		if found.ID != job {
			continue
		}
		switch {
		case found.Ended != "":
			c.refuse(id, "JobEnded", fmt.Sprintf("job %s already ended: %s", job, found.Ended))
		case found.By == "agy":
			c.refuse(id, "CannotStopOneJob", found.By+" cannot stop one job alone, only all of a conversation's jobs at once: interrupt the conversation while it is idle to stop them all")
		default:
			found.Ended, found.StoppedBy = "stopped", author.ID
			s.pushTimelinesLocked(conv.ID)
			return nil, ""
		}
		return nil, replyLost
	}
	c.refuse(id, "NoSuchJob", fmt.Sprintf("conversation %s has no job %s", conv.ID, job))
	return nil, replyLost
}

func (s *appServer) stopJobsLocked(conv *ServerConversation, author ServerAuthor) {
	for i := range conv.Jobs {
		job := &conv.Jobs[i]
		worker := job.Kind == "agent" && job.By == "sigma"
		if job.Ended == "" && !worker {
			job.Ended, job.StoppedBy = "stopped", author.ID
		}
	}
	s.pushTimelinesLocked(conv.ID)
}

func (s *appServer) handleJobsKit(method string, raw json.RawMessage) (any, error, bool) {
	if method != methodHoldRun && method != methodStartJob {
		return nil, nil, false
	}
	var p struct {
		ThreadID string         `json:"threadId"`
		Call     ServerToolCall `json:"call"`
		Title    string         `json:"title"`
		Stays    string         `json:"stays"`
		Job      ServerJob      `json:"job"`
	}
	if err := json.Unmarshal(raw, &p); err != nil {
		return nil, err, true
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	conv := s.convs[p.ThreadID]
	if conv == nil {
		return nil, fmt.Errorf("no conversation %s", p.ThreadID), true
	}
	if method == methodStartJob {
		job := s.startJobLocked(conv, p.Job)
		s.pushTimelinesLocked(conv.ID)
		return job.ID, nil, true
	}
	call := s.toolRequestedLocked(p.ThreadID, p.Call)
	conv.holding = append(conv.holding, serverHolding{call: call, title: p.Title, stays: p.Stays})
	return call, nil, true
}

// HoldRun has a call of the conversation hold its run, and returns the call's id. conversation/background moves it to
// a job titled title, or leaves it holding the run for the reason stays when stays is not empty.
func (s *AppServer) HoldRun(conversation string, call ServerToolCall, title, stays string) string {
	s.t.Helper()
	var id string
	s.call(methodHoldRun, map[string]any{"threadId": conversation, "call": call, "title": title, "stays": stays}, &id)
	return id
}

// StartJob starts a background job of the conversation and returns its id: a command of Sigma's own unless job says
// otherwise. A job by agy refuses job/stop, as agy stops only all of a conversation's jobs at once.
func (s *AppServer) StartJob(conversation string, job ServerJob) string {
	s.t.Helper()
	var id string
	s.call(methodStartJob, map[string]any{"threadId": conversation, "job": job}, &id)
	return id
}
