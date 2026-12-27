package transcript

type AssistantMessage struct {
	Key     string
	Content string
}

type AssistantWindowReport struct {
	DroppedOversize int
	LargestDropped  int
	DroppedOld      int
	OmittedPrefix   bool
}
