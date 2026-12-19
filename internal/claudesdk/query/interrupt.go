package query

import "encoding/json"

// Interrupt stops the turn the CLI is running and returns its receipt as it wrote it, such as {"still_queued": []}.
// It returns once the CLI answers, or with claudesdk.ErrClosed when the query ends first.
func (q *Query) Interrupt() (json.RawMessage, error) { return q.Call("interrupt") }

// StopTask stops the background task named taskID. The CLI answers success for an id it does not know.
func (q *Query) StopTask(taskID string) error {
	_, err := q.Call("stopTask", taskID)
	return err
}
