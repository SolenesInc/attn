package main

import (
	"context"
	"fmt"
	"io"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
)

type matrixStep struct {
	title      string
	scenarios  []string
	check      func(context.Context, string) *finding
	references map[string]sdkparity.Recording
	findings   chan *finding
	took       time.Duration
}

type finding struct {
	scenario  string
	lines     strings.Builder
	failure   string
	reference *sdkparity.Recording
}

func newMatrixStep(title string, scenarios []string, check func(context.Context, string) *finding, references map[string]sdkparity.Recording) *matrixStep {
	return &matrixStep{title: title, scenarios: scenarios, check: check, references: references, findings: make(chan *finding, len(scenarios))}
}

func (f *finding) say(format string, a ...any) {
	fmt.Fprintf(&f.lines, format+"\n", a...)
}

func (f *finding) fail(format string, a ...any) {
	f.failure = fmt.Sprintf(format, a...)
	f.say("FAILED: %s", f.failure)
}

func (s *matrixStep) runInTurn(ctx context.Context) {
	defer close(s.findings)
	started := time.Now()
	for _, name := range s.scenarios {
		s.runUnlessInterrupted(ctx, name)
	}
	s.took = time.Since(started)
}

func (s *matrixStep) runAtOnce(ctx context.Context) {
	defer close(s.findings)
	started := time.Now()
	var all sync.WaitGroup
	for _, name := range s.scenarios {
		all.Go(func() { s.runUnlessInterrupted(ctx, name) })
	}
	all.Wait()
	s.took = time.Since(started)
}

func (s *matrixStep) runUnlessInterrupted(ctx context.Context, name string) {
	if ctx.Err() != nil {
		return
	}
	found := s.check(ctx, name)
	if ctx.Err() == nil {
		s.findings <- found
	}
}

type matrixReport struct {
	w        io.Writer
	failures []string
}

func (r *matrixReport) fail(format string, a ...any) {
	line := fmt.Sprintf(format, a...)
	fmt.Fprintln(r.w, "FAILED: "+line)
	r.failures = append(r.failures, line)
}

func (r *matrixReport) runBeside(ctx context.Context, slow []*matrixStep, lanes ...[]*matrixStep) error {
	for _, step := range slow {
		go step.runAtOnce(ctx)
	}
	for _, lane := range lanes {
		go func() {
			for _, step := range lane {
				step.runInTurn(ctx)
			}
		}()
	}
	for _, step := range append(slices.Concat(lanes...), slow...) {
		r.collect(step)
	}
	return context.Cause(ctx)
}

func (r *matrixReport) collect(step *matrixStep) {
	fmt.Fprintf(r.w, "== %s\n", step.title)
	ran, failed := 0, 0
	for found := range step.findings {
		ran++
		fmt.Fprint(r.w, found.lines.String())
		if found.failure != "" {
			failed++
			r.failures = append(r.failures, found.failure)
		}
		if found.reference != nil {
			step.references[found.scenario] = *found.reference
		}
	}
	fmt.Fprintf(r.w, "== %s took %s: %d of %d scenarios ran, %d failed\n", step.title, step.took.Round(time.Second), ran, len(step.scenarios), failed)
}
