package pty

type AttachBlockData struct {
	ID             uint64
	Pending        bool
	PromptRow      int32
	InputRow       *int32
	InputCol       *int32
	OutputStartRow *int32
	OutputStartCol *int32
	EndCol         *int32
	EndInclusive   bool
	EndRow         *int32
	Command        *string
	ExitCode       *int32
}
