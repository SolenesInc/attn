package portdriver

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/claudesdk/query"
	"github.com/victorarias/attn/internal/sdkparity"
)

// ClaimOptions is a prewarm entry's claim options, its cwd a folder under the run's work folder.
func ClaimOptions(sc sdkparity.Scenario, spec sdkparity.QuerySpec, h Host, sessions []string) (claudesdk.ClaimOptions, error) {
	d := &driver{sc: sc, host: h, sessions: sessions}
	return d.claimOptions(spec)
}

func (d *driver) claimOptions(spec sdkparity.QuerySpec) (claudesdk.ClaimOptions, error) {
	var o claudesdk.ClaimOptions
	if len(spec.Claim) > 0 {
		raw, err := d.markers().Resolve(spec.Claim)
		if err != nil {
			return o, err
		}
		if err := json.Unmarshal(raw, &o); err != nil {
			return o, fmt.Errorf("claim: %w", err)
		}
	}
	work := d.host.Cwd
	if work == "" {
		work = InProcessRoot + "/work"
	}
	o.Cwd = filepath.Join(work, strings.TrimPrefix(o.Cwd, "work"))
	return o, nil
}

// prewarm runs a prewarm entry: prewarm(), then the claim right away, or at each spare step when the entry has one.
func (d *driver) prewarm(spec sdkparity.QuerySpec) error {
	o, err := d.options(spec)
	if err != nil {
		return err
	}
	var given struct {
		Cwd *string `json:"cwd"`
	}
	if len(spec.Options) == 0 || json.Unmarshal(spec.Options, &given) != nil || given.Cwd == nil {
		o.Cwd = claudesdk.Opt[string]{}
	}
	claim, err := d.claimOptions(spec)
	if err != nil {
		return err
	}
	ctx, abort := context.WithCancel(context.Background())
	defer abort()
	if spec.Aborted {
		abort()
	}
	r := &run{d: d, ctx: ctx, abort: abort, options: o, spec: spec, seen: map[string]int{}, changed: make(chan struct{}), waiting: map[string][]waiter{}, quit: make(chan struct{}), done: make(chan struct{})}
	d.mu.Lock()
	d.run = r
	d.mu.Unlock()
	params := query.PrewarmParams{Options: o, HostEnv: d.host.Env, Spawn: d.host.Spawn}
	if spec.StartupTimeout != nil {
		params.InitializeTimeout = *spec.StartupTimeout
	}
	spare, err := query.Prewarm(ctx, params)
	if err != nil {
		d.record(&d.out.Errors, ErrorLine("prewarm", err))
		r.event("error")
		close(r.done)
		r.finish()
		return nil
	}
	recorded := make(chan struct{})
	r.expectOutcome()
	go func() {
		defer close(recorded)
		defer r.outcomeRecorded()
		claimed, err := spare.Claimed()
		if err != nil {
			if ClaimedFollowsQueryError(err) {
				r.outcomeRecorded()
				<-r.done
				r.expectOutcome()
			}
			d.record(&d.out.Calls, claudesdk.Record[any]{{Key: "call", Value: "claimed"}, {Key: "threw", Value: true}})
			d.record(&d.out.Errors, ErrorLine("claimed", err))
			return
		}
		d.record(&d.out.Calls, claudesdk.Record[any]{{Key: "call", Value: "claimed"}, {Key: "result", Value: claimed}})
	}()
	go func() {
		<-spare.Exited()
		<-recorded
		r.event("spare:exited")
		r.mu.Lock()
		unclaimed := r.q == nil
		r.mu.Unlock()
		if unclaimed {
			close(r.done)
		}
	}()
	steps := spec.Steps
	var prompt query.Prompt
	if spec.Prompt == sdkparity.PromptString {
		if len(steps) == 0 || steps[0].Send == nil {
			return errors.New("a string prompt starts with a send step")
		}
		prompt = query.Text(steps[0].Send.Text)
		steps = steps[1:]
	} else {
		r.input = make(chan inputItem)
		prompt = query.Stream(r.stream)
	}
	if !slices.ContainsFunc(steps, func(s sdkparity.StepSpec) bool { return s.Spare != "" }) {
		r.claim(spare, prompt, claim)
	}
	for _, group := range together(steps) {
		step := group[0]
		switch {
		case step.Spare == sdkparity.SpareClaim:
			r.claim(spare, prompt, claim)
		case step.Spare == sdkparity.SpareClose:
			spare.Close()
		case step.Kill != "":
			if err := d.kill(step.Kill); err != nil {
				return err
			}
		default:
			if err := r.step(group); err != nil {
				r.abandon()
				return err
			}
		}
	}
	r.mu.Lock()
	claimed := r.q != nil
	r.mu.Unlock()
	if !claimed {
		spare.Close()
	}
	r.finish()
	<-recorded
	d.sessions = append(d.sessions, r.firstSession())
	return nil
}

// ClaimedFollowsQueryError says the reference's thread writes claimed's error after the query's: a claim that the exit
// or an abort ends rejects with the query's own error, one step behind it (lifecycle/spare-claim-open-at-exit,
// spare-claim-open-at-abort). A caller of the port sees no order, since the two reach it on channels of their own.
func ClaimedFollowsQueryError(err error) bool {
	return claudesdk.Unanswered(err) && !errors.Is(err, claudesdk.ErrClosed)
}

func (r *run) claim(spare *query.Spare, p query.Prompt, o claudesdk.ClaimOptions) {
	r.mu.Lock()
	q, err := spare.Claim(p, o)
	if err == nil {
		r.q = q
	}
	r.mu.Unlock()
	if err != nil {
		r.d.record(&r.d.out.Calls, claudesdk.Record[any]{{Key: "call", Value: "claim"}, {Key: "threw", Value: true}})
		r.d.record(&r.d.out.Errors, ErrorLine("claim", err))
		return
	}
	r.startReader()
}

// kill signals the CLI process the tap started last, by the pid the tap wrote at spawn. A stand-in plays its recorded
// end itself, so a run with no tap signals nothing.
func (d *driver) kill(signal string) error {
	if d.host.Processes == "" {
		return nil
	}
	pids, err := filepath.Glob(filepath.Join(d.host.Processes, "*", "pids"))
	if err != nil || len(pids) == 0 {
		return fmt.Errorf("kill %s: no CLI process to signal in %s", signal, d.host.Processes)
	}
	slices.SortFunc(pids, func(a, b string) int { return processIndex(a) - processIndex(b) })
	data, err := os.ReadFile(pids[len(pids)-1])
	if err != nil {
		return err
	}
	pid, err := strconv.Atoi(strings.TrimSpace(string(data)))
	if err != nil {
		return err
	}
	sig := map[string]syscall.Signal{"SIGTERM": syscall.SIGTERM, "SIGKILL": syscall.SIGKILL}[signal]
	return syscall.Kill(pid, sig)
}

func processIndex(pids string) int {
	n, _ := strconv.Atoi(filepath.Base(filepath.Dir(pids)))
	return n
}
