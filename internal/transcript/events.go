package transcript

type Event struct {
	Cursor     string `json:"cursor"`
	Timestamp  string `json:"timestamp,omitempty"`
	Kind       string `json:"kind"`
	Role       string `json:"role,omitempty"`
	Text       string `json:"text,omitempty"`
	ToolName   string `json:"tool_name,omitempty"`
	ToolCallID string `json:"tool_call_id,omitempty"`
	IsError    bool   `json:"is_error,omitempty"`
}

type EventPage struct {
	Events       []Event
	NextCursor   string
	AtEnd        bool
	BeforeCursor string
	AtStart      bool
}

type PageOptions struct {
	Forward bool
	Cursor  string
	Query   string
	Limit   int
}
