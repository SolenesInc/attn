package query

import (
	"context"
	"encoding/json"
	"errors"
	"math/rand/v2"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/claudesdk"
)

type PrewarmParams struct {
	Options           claudesdk.Options
	InitializeTimeout time.Duration
	HostEnv           []string
	Spawn             claudesdk.SpawnClaudeCodeProcess
}

// Spare is the SDK's SpareProcess: a CLI that started and answered initialize before the session it serves is known.
// Claim binds it once; Close discards it.
type Spare struct {
	q       *Query
	claimed chan struct{}
	exited  chan struct{}
	result  claudesdk.Claimed
	err     error

	mu     sync.Mutex
	taken  bool
	closed bool
}

var (
	ErrSpareClaimed = errors.New("claudesdk: SpareProcess.claim() can only be called once")
	ErrSpareGone    = errors.New("claudesdk: the spare was closed or has exited")
)

// Prewarm starts a spare as the SDK's prewarm() does and returns once the CLI answered initialize. Cancelling ctx
// aborts it, before or after its claim.
func Prewarm(ctx context.Context, p PrewarmParams) (*Spare, error) {
	initialized := make(chan claudesdk.Resolve, 1)
	claimed := make(chan claudesdk.Resolve, 1)
	b := claudesdk.Beginning{Startup: true}
	if p.InitializeTimeout != 0 {
		b.InitializeTimeout = claudesdk.Value(int64(p.InitializeTimeout))
	}
	q, err := launch(ctx, p.Options, p.HostEnv, p.Spawn, b, entryPrewarm, map[string]chan<- claudesdk.Resolve{
		claudesdk.InitializeRef: initialized, claudesdk.ClaimedRef: claimed,
	})
	if err != nil {
		return nil, err
	}
	if err := q.awaitInitialize(initialized); err != nil {
		return nil, err
	}
	s := &Spare{q: q, claimed: make(chan struct{}), exited: make(chan struct{})}
	go s.settle(claimed)
	go func() {
		<-q.gone
		<-s.claimed
		close(s.exited)
	}()
	return s, nil
}

func (s *Spare) settle(claimed <-chan claudesdk.Resolve) {
	r := <-claimed
	if r.Err == nil {
		s.err = json.Unmarshal(r.Value, &s.result)
	} else {
		s.err = r.Err
	}
	close(s.claimed)
}

// Claim binds the spare to a session and sends its prompt, as SpareProcess.claim() does: it returns the Query at
// once, and Claimed says whether the CLI took the claim. It fails, sending nothing, on a second call, after Close or
// the CLI's exit, and on settings that govern hooks, which leave the spare parked.
func (s *Spare) Claim(p Prompt, o claudesdk.ClaimOptions) (*Query, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	switch {
	case s.taken:
		return nil, ErrSpareClaimed
	case s.closed || s.gone():
		return nil, ErrSpareGone
	}
	if err := claudesdk.CheckClaim(o); err != nil {
		return nil, err
	}
	if !filepath.IsAbs(o.Cwd) {
		abs, err := filepath.Abs(o.Cwd)
		if err != nil {
			return nil, err
		}
		o.Cwd = abs
	}
	s.taken = true
	s.q.step(claudesdk.Claim{At: now(), Options: o})
	s.q.send(p)
	return s.q, nil
}

func (s *Spare) gone() bool {
	select {
	case <-s.q.gone:
		return true
	default:
		return false
	}
}

// Claimed waits until the CLI answered the claim and the settings sent with it, as SpareProcess.claimed settles: a
// *claudesdk.ClaimError says why it rejected, or the query's own error or claudesdk.ErrClosed that the query ended with
// the claim under way.
func (s *Spare) Claimed() (claudesdk.Claimed, error) {
	<-s.claimed
	return s.result, s.err
}

// Exited closes once the CLI exited, claimed or not, and its parking folder is gone.
func (s *Spare) Exited() <-chan struct{} { return s.exited }

// Close discards the spare before a claim, rejecting Claimed with spare_closed; after one it closes the Query.
func (s *Spare) Close() {
	s.mu.Lock()
	s.closed = true
	s.mu.Unlock()
	_ = s.q.Close()
}

// parkingName is the folder prewarm() parks a spare in: spare- and 6 letters or digits, under the CLI's config home
// (lifecycle/spare-model-call spawned in spares/spare-B6MDVO).
const parkingName = "spare-"

const parkingLetters = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"

func makeParkingFolder(env []string) (string, error) {
	spares := filepath.Join(configHome(env), "spares")
	if err := os.MkdirAll(spares, 0o700); err != nil {
		return "", err
	}
	for {
		name := make([]byte, 6)
		for i := range name {
			name[i] = parkingLetters[rand.IntN(len(parkingLetters))]
		}
		dir := filepath.Join(spares, parkingName+string(name))
		err := os.Mkdir(dir, 0o700)
		if errors.Is(err, os.ErrExist) {
			continue
		}
		return dir, err
	}
}

func configHome(env []string) string {
	home := ""
	for _, kv := range env {
		switch k, v, _ := strings.Cut(kv, "="); k {
		case "CLAUDE_CONFIG_DIR":
			if v != "" {
				return v
			}
		case "HOME":
			home = v
		}
	}
	return filepath.Join(home, ".claude")
}

func removeParkingFolder(dir string) {
	if dir != "" {
		_ = os.RemoveAll(dir)
	}
}
