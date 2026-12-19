package query

import "encoding/json"

func (q *Query) Interrupt() (json.RawMessage, error) { return q.Call("interrupt") }

func (q *Query) StopTask(taskID string) error {
	_, err := q.Call("stopTask", taskID)
	return err
}
