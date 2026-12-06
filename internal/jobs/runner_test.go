package jobs

import (
	"context"
	"errors"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"
)

const testPoll = 2 * time.Millisecond

func TestEnqueueDuringAUniqueJobRunsOneFollowupAfterTheCurrentPass(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		r, _ := newBubbleRunner(t, nil)
		started := make(chan int)
		finishFirst := make(chan struct{})
		var runs atomic.Int32
		mustRegister(t, r, "keep", func(ctx context.Context, _ *Job) (any, error) {
			n := int(runs.Add(1))
			select {
			case started <- n:
			case <-ctx.Done():
				return nil, ctx.Err()
			}
			if n == 1 {
				select {
				case <-finishFirst:
				case <-ctx.Done():
					return nil, ctx.Err()
				}
			}
			return nil, nil
		})
		mustStart(t, r)
		job, err := r.Enqueue("keep", EnqueueOptions{UniqueKey: "all"})
		if err != nil {
			t.Fatal(err)
		}
		if n := <-started; n != 1 {
			t.Fatalf("first pass = %d", n)
		}
		for range 3 {
			if _, err := r.Enqueue("keep", EnqueueOptions{UniqueKey: "all"}); err != nil {
				t.Fatal(err)
			}
		}
		close(finishFirst)
		if n := <-started; n != 2 {
			t.Fatalf("followup pass = %d", n)
		}
		synctest.Wait()
		if got := mustGet(t, r, job.ID).State; got != StateDone || runs.Load() != 2 {
			t.Fatalf("coalesced job: state=%s, runs=%d; want done after two passes", got, runs.Load())
		}
	})
}

func newTestRunner(t *testing.T, tune func(*Options)) (*Runner, *memStore) {
	t.Helper()
	store := newMemStore()
	opts := Options{
		Store:        store,
		PollInterval: testPoll,
		Log:          func(string, ...interface{}) {},
	}
	if tune != nil {
		tune(&opts)
	}
	r := New(opts)
	t.Cleanup(r.Stop)
	return r, store
}

func newBubbleRunner(t *testing.T, tune func(*Options)) (*Runner, *memStore) {
	t.Helper()
	store := newMemStore()
	opts := Options{
		Store: store,
		Log:   func(string, ...any) {},
	}
	if tune != nil {
		tune(&opts)
	}
	r := New(opts)
	t.Cleanup(r.Stop)
	return r, store
}

func mustStart(t *testing.T, r *Runner) {
	t.Helper()
	if err := r.Start(); err != nil {
		t.Fatalf("start: %v", err)
	}
}

func mustRegister(t *testing.T, r *Runner, kind string, fn HandlerFunc) {
	t.Helper()
	if err := r.Register(kind, fn); err != nil {
		t.Fatalf("register %s: %v", kind, err)
	}
}

func mustGet(t *testing.T, r *Runner, id string) *Job {
	t.Helper()
	j, err := r.Get(id)
	if err != nil {
		t.Fatalf("get %s: %v", id, err)
	}
	if j == nil {
		t.Fatalf("job %s is gone", id)
	}
	return j
}

func TestCancelWaitsForTheCommitFence(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		r, _ := newBubbleRunner(t, nil)
		committing := make(chan struct{})
		finishCommit := make(chan struct{})
		var wrote atomic.Bool
		mustRegister(t, r, "commits", func(ctx context.Context, job *Job) (any, error) {
			if !job.CommitGuard.Enter() {
				return nil, errors.New("fenced before commit")
			}
			defer job.CommitGuard.Leave()
			close(committing)
			<-finishCommit
			if ctx.Err() != nil {
				return nil, ctx.Err()
			}
			wrote.Store(true)
			return nil, nil
		})
		mustStart(t, r)

		job, err := r.Enqueue("commits", EnqueueOptions{})
		if err != nil {
			t.Fatalf("enqueue: %v", err)
		}
		<-committing

		cancelReturned := make(chan struct{})
		go func() {
			r.Cancel(job.ID)
			close(cancelReturned)
		}()

		synctest.Wait()
		select {
		case <-cancelReturned:
			t.Fatal("Cancel returned while the handler was inside its commit fence")
		default:
		}

		close(finishCommit)
		<-cancelReturned
		if !wrote.Load() {
			t.Error("the durable write was torn by the cancel")
		}
		if got := mustGet(t, r, job.ID).State; got != StateDone {
			t.Errorf("state = %s, want done — the fenced run completed", got)
		}
	})
}

func TestCancelBeforeTheFenceStopsTheWrite(t *testing.T) {
	r, _ := newTestRunner(t, nil)
	started := make(chan struct{})
	var wrote atomic.Bool
	mustRegister(t, r, "commits", func(ctx context.Context, job *Job) (any, error) {
		close(started)
		<-ctx.Done()
		if !job.CommitGuard.Enter() {
			return nil, errors.New("cancelled before commit")
		}
		defer job.CommitGuard.Leave()
		wrote.Store(true)
		return nil, nil
	})
	mustStart(t, r)

	job, err := r.Enqueue("commits", EnqueueOptions{})
	if err != nil {
		t.Fatalf("enqueue: %v", err)
	}
	<-started
	r.Cancel(job.ID)

	if wrote.Load() {
		t.Error("the handler committed after being fenced")
	}
	if got := mustGet(t, r, job.ID).State; got != StateFailed {
		t.Errorf("state = %s, want failed — the cancelled run recorded its outcome", got)
	}
}
