package query

import "github.com/victorarias/attn/internal/claudesdk"

// RewindFiles sends rewind_files and returns the CLI's answer. The CLI refuses it, as a *claudesdk.ControlError, on a
// query without Options.EnableFileCheckpointing or for a message with no checkpoint.
func (q *Query) RewindFiles(userMessageID string, options claudesdk.RewindFilesOptions) (claudesdk.RewindFilesResult, error) {
	return q.Call("rewindFiles", userMessageID, options)
}
