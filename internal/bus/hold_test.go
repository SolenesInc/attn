package bus

import (
	"context"
	"sync"
	"testing"
	"testing/synctest"
	"time"
)

func TestHoldBlocksAnnounceAndDurableDrainUntilReleased(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		s := newMemStore()
		s.attempts = make(chan cursorAttempt, 32)
		b := New(Options{
			Store:        s,
			PollInterval: time.Second,
			Now:          func() time.Time { return statusNow },
		})
		defer b.Stop()

		ephemeral := make(chan Event, 16)
		unsub := b.Subscribe(All, func(ev Event) { ephemeral <- ev })
		defer unsub()

		durableHandled := make(chan Event, 16)
		if err := b.Register("c", All, func(_ context.Context, ev Event) error {
			durableHandled <- ev
			return nil
		}); err != nil {
			t.Fatal(err)
		}
		if err := b.Start(); err != nil {
			t.Fatal(err)
		}

		if _, err := b.Publish("session.state.changed", "s1", nil); err != nil {
			t.Fatal(err)
		}
		if ev := <-ephemeral; ev.Seq != 1 {
			t.Fatalf("first ephemeral seq = %d, want 1", ev.Seq)
		}
		if ev := <-durableHandled; ev.Seq != 1 {
			t.Fatalf("first durable seq = %d, want 1", ev.Seq)
		}
		waitAttempt(t, s, 1, true)
		synctest.Wait()

		heldSeq, err := s.Append(Event{Name: "session.state.changed", Subject: "s1"}, statusNow)
		if err != nil {
			t.Fatal(err)
		}
		tok := b.Hold(heldSeq)
		if tok == 0 {
			t.Fatal("Hold returned zero token")
		}

		var wg sync.WaitGroup
		wg.Add(1)
		go func() {
			defer wg.Done()
			if _, err := b.Publish("ask.opened", "a1", nil); err != nil {
				t.Errorf("concurrent Publish: %v", err)
			}
			b.Announce()
		}()
		wg.Wait()

		b.Wake("c")
		synctest.Wait()
		time.Sleep(3 * time.Second)
		synctest.Wait()

		if got := b.announcedUpTo(3); got != 1 {
			t.Fatalf("announcedUpTo(3) while held at %d = %d, want 1", heldSeq, got)
		}
		select {
		case ev := <-ephemeral:
			t.Fatalf("ephemeral subscriber saw held event seq %d (%s) before Release", ev.Seq, ev.Name)
		default:
		}
		select {
		case ev := <-durableHandled:
			t.Fatalf("durable consumer saw held event seq %d (%s) before Release", ev.Seq, ev.Name)
		default:
		}
		if got := cursorOf(s); got != 1 {
			t.Fatalf("durable cursor moved to %d while held, want 1", got)
		}

		if !b.Release(tok) {
			t.Fatal("Release returned false for active token")
		}
		if b.Release(tok) {
			t.Fatal("second Release returned true for already-released token")
		}
		b.Announce()

		for _, wantSeq := range []int64{2, 3} {
			if ev := <-ephemeral; ev.Seq != wantSeq {
				t.Fatalf("ephemeral seq after Release = %d, want %d", ev.Seq, wantSeq)
			}
			if ev := <-durableHandled; ev.Seq != wantSeq {
				t.Fatalf("durable seq after Release = %d, want %d", ev.Seq, wantSeq)
			}
			waitAttempt(t, s, wantSeq, true)
		}
	})
}

func TestConcurrentHoldsReleaseOutOfOrderAndAdvanceToNextMinHeld(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		s := newMemStore()
		s.attempts = make(chan cursorAttempt, 32)
		b := New(Options{
			Store:        s,
			PollInterval: time.Hour,
			Now:          func() time.Time { return statusNow },
		})
		defer b.Stop()

		ephemeral := make(chan Event, 16)
		unsub := b.Subscribe(All, func(ev Event) { ephemeral <- ev })
		defer unsub()

		durableHandled := make(chan Event, 16)
		if err := b.Register("c", All, func(_ context.Context, ev Event) error {
			durableHandled <- ev
			return nil
		}); err != nil {
			t.Fatal(err)
		}
		if err := b.Start(); err != nil {
			t.Fatal(err)
		}

		seq1, err := s.Append(Event{Name: "session.state.changed", Subject: "s1"}, statusNow)
		if err != nil {
			t.Fatal(err)
		}
		tok1 := b.Hold(seq1)

		seq2, err := s.Append(Event{Name: "ask.opened", Subject: "a1"}, statusNow)
		if err != nil {
			t.Fatal(err)
		}
		seq3, err := s.Append(Event{Name: "session.state.changed", Subject: "s2"}, statusNow)
		if err != nil {
			t.Fatal(err)
		}
		tok3 := b.Hold(seq3)

		seq4, err := s.Append(Event{Name: "ask.opened", Subject: "a2"}, statusNow)
		if err != nil {
			t.Fatal(err)
		}
		if seq1 != 1 || seq2 != 2 || seq3 != 3 || seq4 != 4 {
			t.Fatalf("seqs = [%d %d %d %d], want [1 2 3 4]", seq1, seq2, seq3, seq4)
		}

		b.Announce()
		synctest.Wait()
		select {
		case ev := <-ephemeral:
			t.Fatalf("unexpected ephemeral seq %d while held at 1 and 3", ev.Seq)
		default:
		}

		b.Release(tok3)
		b.Announce()
		synctest.Wait()
		if got := b.announcedUpTo(4); got != 0 {
			t.Fatalf("after releasing higher hold (3), announcedUpTo(4) = %d, want 0", got)
		}
		select {
		case ev := <-ephemeral:
			t.Fatalf("unexpected ephemeral seq %d while lower hold (1) still active", ev.Seq)
		default:
		}

		tok3Again := b.Hold(seq3)
		b.Release(tok1)
		b.Announce()
		for _, wantSeq := range []int64{1, 2} {
			if ev := <-ephemeral; ev.Seq != wantSeq {
				t.Fatalf("ephemeral seq after releasing lower hold = %d, want %d", ev.Seq, wantSeq)
			}
			if ev := <-durableHandled; ev.Seq != wantSeq {
				t.Fatalf("durable seq after releasing lower hold = %d, want %d", ev.Seq, wantSeq)
			}
			waitAttempt(t, s, wantSeq, true)
		}
		synctest.Wait()
		if got := b.announcedUpTo(4); got != 2 {
			t.Fatalf("announcedUpTo(4) while held at 3 = %d, want 2", got)
		}
		select {
		case ev := <-ephemeral:
			t.Fatalf("ephemeral leaked seq %d past hold at 3", ev.Seq)
		default:
		}
		select {
		case ev := <-durableHandled:
			t.Fatalf("durable leaked seq %d past hold at 3", ev.Seq)
		default:
		}

		b.Release(tok3Again)
		b.Announce()
		for _, wantSeq := range []int64{3, 4} {
			if ev := <-ephemeral; ev.Seq != wantSeq {
				t.Fatalf("ephemeral seq after releasing final hold = %d, want %d", ev.Seq, wantSeq)
			}
			if ev := <-durableHandled; ev.Seq != wantSeq {
				t.Fatalf("durable seq after releasing final hold = %d, want %d", ev.Seq, wantSeq)
			}
			waitAttempt(t, s, wantSeq, true)
		}
	})
}

func TestStopClearsActiveHoldsAndRejectsFutureHolds(t *testing.T) {
	s := newMemStore()
	b := New(Options{Store: s, Now: func() time.Time { return statusNow }})
	seq, err := s.Append(Event{Name: "session.state.changed", Subject: "s1"}, statusNow)
	if err != nil {
		t.Fatal(err)
	}
	tok := b.Hold(seq)
	if tok == 0 {
		t.Fatal("Hold returned zero token before Stop")
	}
	b.Stop()
	if got := b.minHeld.Load(); got != 0 {
		t.Fatalf("minHeld after Stop = %d, want 0", got)
	}
	if later := b.Hold(seq); later != 0 {
		t.Fatalf("Hold after Stop = %d, want 0", later)
	}
	if b.Release(tok) {
		t.Fatal("Release after Stop returned true, want false")
	}
}
