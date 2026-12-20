package claude

import (
	"context"
	"fmt"
	"os"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/claudesdk/query"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
)

func spareUnusable(format string, args ...any) error {
	return fmt.Errorf("%w: %s", harness.ErrSpareUnusable, fmt.Sprintf(format, args...))
}

// startSpare prewarms claude as a cold one-shot starts it, in a scratch folder of its own and with no instructions or
// model yet: a call claims it with those and gets the answer a cold call would.
func startSpare(ctx context.Context, host harness.Host, executable string) (harness.Spare, error) {
	if !headless.Enabled() {
		return nil, headless.Refusal("claude spare")
	}
	dir, err := os.MkdirTemp("", "attn-one-shot-*")
	if err != nil {
		return nil, fmt.Errorf("create the spare's scratch directory: %w", err)
	}
	options, err := claudeHeadlessOptions(headless.TaskRequest{Executable: executable, UserEnv: harness.UserEnv(host), WorkDir: dir, DisableTools: true})
	if err != nil {
		_ = os.RemoveAll(dir)
		return nil, err
	}
	ctx, cancel := context.WithCancel(ctx)
	s := &claudeSpare{dir: dir, cancel: cancel, ready: make(chan struct{})}
	options.Stderr = func(line string) { _, _ = s.stderr.Write([]byte(line)) }
	if !host.Life().Go("claudeSparePrewarm", func() {
		defer close(s.ready)
		s.spare, s.err = query.Prewarm(ctx, query.PrewarmParams{Options: options})
	}) {
		cancel()
		_ = os.RemoveAll(dir)
		return nil, spareUnusable("attn is stopping")
	}
	return s, nil
}

type claudeSpare struct {
	dir    string
	cancel context.CancelFunc
	ready  chan struct{}
	spare  *query.Spare
	err    error
	stderr headless.BoundedOutput
	used   sync.Once
}

func (s *claudeSpare) Close() {
	s.cancel()
	<-s.ready
	if s.spare != nil {
		s.spare.Close()
		<-s.spare.Exited()
	}
	_ = os.RemoveAll(s.dir)
}

func (s *claudeSpare) Answer(ctx context.Context, request harness.OneShotRequest) (harness.OneShotResult, error) {
	answered := false
	var result harness.OneShotResult
	err := spareUnusable("the spare already answered a call")
	s.used.Do(func() {
		answered = true
		result, err = s.answer(ctx, request)
	})
	if answered {
		s.Close()
	}
	return result, err
}

func (s *claudeSpare) answer(ctx context.Context, request harness.OneShotRequest) (harness.OneShotResult, error) {
	if request.Effort != "" || len(request.Schema) > 0 || request.Bound != (harness.Bound{}) || request.Dir != "" {
		return harness.OneShotResult{}, spareUnusable("a claim sets only the model and the instructions")
	}
	stop := context.AfterFunc(ctx, s.cancel)
	defer stop()
	select {
	case <-s.ready:
	case <-ctx.Done():
		return harness.OneShotResult{}, ctx.Err()
	}
	if s.err != nil {
		return harness.OneShotResult{}, spareUnusable("start claude: %v%s", s.err, s.diagnostics())
	}
	claim := claudesdk.ClaimOptions{Cwd: s.dir}
	if model := strings.TrimSpace(request.Model); model != "" {
		claim.Model = claudesdk.Value(model)
	}
	if system := strings.TrimSpace(request.System); system != "" {
		claim.AppendSystemPrompt = claudesdk.Value(system)
	}
	q, err := s.spare.Claim(query.Text(request.Input), claim)
	if err != nil {
		return harness.OneShotResult{}, spareUnusable("claim: %v", err)
	}
	run, err := claudeTaskResult(q, &s.stderr)
	if _, refused := s.spare.Claimed(); refused != nil && ctx.Err() == nil {
		return harness.OneShotResult{}, spareUnusable("claude refused the call: %v%s", refused, s.diagnostics())
	}
	return headless.OneShotResult(run), err
}

func (s *claudeSpare) diagnostics() string {
	if text := strings.TrimSpace(s.stderr.String()); text != "" {
		return ": " + headless.ClassifyFailure(text)
	}
	return ""
}
