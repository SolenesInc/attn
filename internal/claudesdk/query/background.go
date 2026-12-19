package query

import (
	"encoding/json"

	"github.com/victorarias/attn/internal/claudesdk"
)

// BackgroundTasks is backgroundTasks(toolUseId?): it moves the running foreground task toolUseID started to the
// background, or every one when toolUseID is absent, and reports false only when toolUseID named none.
func (q *Query) BackgroundTasks(toolUseID claudesdk.Opt[string]) (bool, error) {
	var args []any
	if id, ok := toolUseID.Get(); ok {
		args = append(args, id)
	}
	raw, err := q.Call("backgroundTasks", args...)
	if err != nil {
		return false, err
	}
	var moved bool
	err = json.Unmarshal(raw, &moved)
	return moved, err
}
