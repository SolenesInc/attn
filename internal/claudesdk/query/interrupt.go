package query

import (
	"encoding/json"

	"github.com/victorarias/attn/internal/claudesdk"
)

func (q *Query) Interrupt(options claudesdk.InterruptOptions) (json.RawMessage, error) {
	return q.Call("interrupt", options)
}

func (q *Query) StopTask(taskID string) error {
	_, err := q.Call("stopTask", taskID)
	return err
}
