package bus

import (
	"context"
	"testing"
	"testing/synctest"
	"time"
)

func TestDurableConsumerDoesNotDrainUnannouncedEventsUntilAnnounced(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		s := newMemStore()
		s.attempts = make(chan cursorAttempt, 16)
		b := New(Options{
			Store:        s,
			PollInterval: time.Second,
			Now:          func() time.Time { return statusNow },
		})
		defer b.Stop()

		handled := make(chan Event, 8)
		if err := b.Register("c", Filter{"session.*"}, func(_ context.Context, ev Event) error {
			handled <- ev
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
		first := <-handled
		if first.Seq != 1 {
			t.Fatalf("first seq = %d, want 1", first.Seq)
		}
		waitAttempt(t, s, 1, true)
		synctest.Wait()

		unannouncedSeq, err := s.Append(Event{Name: "session.state.changed", Subject: "s1"}, statusNow)
		if err != nil {
			t.Fatal(err)
		}
		if unannouncedSeq != 2 {
			t.Fatalf("unannounced seq = %d, want 2", unannouncedSeq)
		}

		b.Wake("c")
		synctest.Wait()
		time.Sleep(3 * time.Second)
		synctest.Wait()

		select {
		case ev := <-handled:
			t.Fatalf("durable consumer drained unannounced event seq %d before Announce", ev.Seq)
		default:
		}
		if got := cursorOf(s); got != 1 {
			t.Fatalf("cursor moved to %d before Announce, want 1", got)
		}

		b.Announce()
		second := <-handled
		if second.Seq != 2 {
			t.Fatalf("second seq = %d, want 2", second.Seq)
		}
		waitAttempt(t, s, 2, true)
	})
}

func TestDurableConsumerDrainsUnannouncedRowsAlreadyPresentOnRestart(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		s := newMemStore()
		s.attempts = make(chan cursorAttempt, 16)
		if err := s.SaveConsumer(Consumer{Name: "c", Cursor: 0, Filter: "session.*", Enabled: true}, statusNow); err != nil {
			t.Fatal(err)
		}
		if _, err := s.Append(Event{Name: "session.state.changed", Subject: "s1"}, statusNow); err != nil {
			t.Fatal(err)
		}

		b := New(Options{
			Store:        s,
			PollInterval: time.Hour,
			Now:          func() time.Time { return statusNow },
		})
		defer b.Stop()

		handled := make(chan Event, 4)
		if err := b.Register("c", Filter{"session.*"}, func(_ context.Context, ev Event) error {
			handled <- ev
			return nil
		}); err != nil {
			t.Fatal(err)
		}
		if err := b.Start(); err != nil {
			t.Fatal(err)
		}

		ev := <-handled
		if ev.Seq != 1 {
			t.Fatalf("restarted seq = %d, want 1", ev.Seq)
		}
		waitAttempt(t, s, 1, true)
	})
}
