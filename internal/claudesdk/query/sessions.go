package query

import "github.com/victorarias/attn/internal/claudesdk"

func (q *Query) RewindFiles(userMessageID string, options claudesdk.RewindFilesOptions) (claudesdk.RewindFilesResult, error) {
	return q.Call("rewindFiles", userMessageID, options)
}
