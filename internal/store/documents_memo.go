package store

import (
	"sync/atomic"
)

type documentWrites struct {
	fenced atomic.Bool
}
