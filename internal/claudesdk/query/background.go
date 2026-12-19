package query

import (
	"encoding/json"

	"github.com/victorarias/attn/internal/claudesdk"
)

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
