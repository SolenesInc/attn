package harness

import (
	"context"
	"encoding/json"
	"errors"
	"time"
)

type OneShot interface {
	Run(ctx context.Context, req OneShotRequest) (OneShotResult, error)
}

type OneShotRequest struct {
	Profile string
	Model   string
	Effort  string
	System  string
	Input   string
	Schema  json.RawMessage
	Dir     string
	Bound   Bound
}

type Bound struct {
	MaxTurns   int
	MaxCostUSD string
}

type OneShotResult struct {
	Model         string
	Text          string
	Structured    json.RawMessage
	Diagnostics   string
	FailureOutput string
	Usage         OneShotUsage
}

type OneShotUsage struct {
	In, Out               int
	CacheRead, CacheWrite int
	CostUSD               float64
	ModelTime             time.Duration
	Turns                 int
}

type SpareStarter interface {
	StartSpare(ctx context.Context) (Spare, error)
}

type Spare interface {
	Answer(ctx context.Context, req OneShotRequest) (OneShotResult, error)
	Close()
}

var ErrSpareUnusable = errors.New("spare unusable")
