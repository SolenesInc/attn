package store

import (
	"time"
)

type SessionRuntimeRecords struct {
	Live                       bool
	Agent                      string
	PendingConversations       string
	PullRequests               string
	FileReports                string
	HomeID                     string
	ConversationNativeID       string
	ConversationTranscriptPath string
	ServerCompletion           int64
	Background                 string
	NotificationStop           bool
	JudgedThrough              time.Time
}
