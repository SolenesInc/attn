package harness

import "context"

type Channel interface {
	Reach(ctx context.Context, s SessionFacts) Reach
}

type Reach struct {
	Up     bool
	Reason string
}
