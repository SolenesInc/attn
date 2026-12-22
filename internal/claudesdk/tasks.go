package claudesdk

import (
	"encoding/json"
	"slices"
)

type backgroundState struct {
	Tasks []Task `json:"tasks,omitzero"`
}

type Task struct {
	ID          string `json:"id"`
	RunID       string `json:"run_id,omitzero"`
	Type        string `json:"type,omitzero"`
	Description string `json:"description,omitzero"`
	StartTime   int64  `json:"start_time,omitzero"`
	Ambient     bool   `json:"ambient,omitzero"`
	Waiting     bool   `json:"waiting,omitzero"`
}

func (b backgroundState) find(id string) int {
	return slices.IndexFunc(b.Tasks, func(t Task) bool { return t.ID == id })
}

type backgroundTasksChanged struct {
	Tasks []struct {
		TaskID      string `json:"task_id"`
		RunID       string `json:"run_id"`
		TaskType    string `json:"task_type"`
		Description string `json:"description"`
		StartTime   int64  `json:"start_time"`
		Ambient     bool   `json:"ambient"`
	} `json:"tasks"`
	WaitingTaskIDs []string `json:"waiting_task_ids"`
}

func (s *State) replaceTasks(m Message) {
	var f backgroundTasksChanged
	if json.Unmarshal(m.Raw, &f) != nil {
		return
	}
	var next []Task
	for _, t := range f.Tasks {
		next = append(next, Task{ID: t.TaskID, RunID: t.RunID, Type: t.TaskType, Description: t.Description, StartTime: t.StartTime, Ambient: t.Ambient})
	}
	for _, id := range f.WaitingTaskIDs {
		if slices.ContainsFunc(next, func(t Task) bool { return t.ID == id }) {
			continue
		}
		w := Task{ID: id}
		if i := s.d.Background.find(id); i >= 0 {
			w = s.d.Background.Tasks[i]
		}
		w.Waiting = true
		next = append(next, w)
	}
	if slices.Equal(next, s.d.Background.Tasks) {
		return
	}
	s.d.Background.Tasks = next
	s.touch()
}

func (s *State) startTask(m Message) {
	var f struct {
		TaskID string `json:"task_id"`
		RunID  string `json:"run_id"`
	}
	if json.Unmarshal(m.Raw, &f) != nil || f.RunID == "" {
		return
	}
	i := s.d.Background.find(f.TaskID)
	if i < 0 {
		return
	}
	t := &s.d.Background.Tasks[i]
	if f.RunID <= t.RunID {
		return
	}
	t.RunID, t.Waiting = f.RunID, false
	s.touch()
}
