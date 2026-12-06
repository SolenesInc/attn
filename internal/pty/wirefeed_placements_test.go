//go:build cgo && ((darwin && arm64) || (linux && amd64) || (linux && arm64))

package pty

import (
	"testing"

	"github.com/victorarias/attn/internal/ghosttyvt"
)

type placementRecorder struct {
	feed     *wireFeeder
	term     *ghosttyvt.Terminal
	updates  []PlacementUpdate
	observed int
	seq      uint32
}

func newPlacementRecorder(t *testing.T, cols, rows int, limit uint64) *placementRecorder {
	t.Helper()
	term := newKittyTerminal(t, cols, rows, ghosttyvt.Options{KittyImageStorageLimit: limit})
	feed := newWireFeeder(term, 0, nil, 0)
	if feed == nil {
		t.Fatal("newWireFeeder returned nil for a live terminal")
	}
	t.Cleanup(feed.close)

	rec := &placementRecorder{feed: feed, term: term}
	placementReadHook = func() { rec.observed++ }
	t.Cleanup(func() { placementReadHook = nil })
	return rec
}

func (r *placementRecorder) write(chunk string) {
	r.seq++
	r.feed.feed([]byte(chunk))
	if set, changed := r.feed.changedPlacements(); changed {
		r.updates = append(r.updates, PlacementUpdate{Seq: r.seq, Placements: set})
	}
}

func (r *placementRecorder) last(t *testing.T) PlacementUpdate {
	t.Helper()
	if len(r.updates) == 0 {
		t.Fatal("no placement update was produced")
	}
	return r.updates[len(r.updates)-1]
}

func TestPlacementUpdateFollowsAScrollOnPlainOutput(t *testing.T) {
	rec := newPlacementRecorder(t, 20, 8, mirrorStorageLimit)

	rec.write("\x1b[7;1H")
	rec.write(kittyPlaceRGB(41, 16, 32, ""))
	placed := rec.last(t)
	if len(placed.Placements) != 1 {
		t.Fatalf("placements after the image = %+v, want one", placed.Placements)
	}
	startRow := placed.Placements[0].ViewportRow

	rec.write("\r\nplain output\r\nthat scrolls\r\n")

	moved := rec.last(t)
	if len(rec.updates) != 2 {
		t.Fatalf("updates = %d, want the placement and the scroll that moved it", len(rec.updates))
	}
	if len(moved.Placements) != 1 {
		t.Fatalf("placements after the scroll = %+v, want the image still described", moved.Placements)
	}
	if got := moved.Placements[0].ViewportRow; got >= startRow {
		t.Errorf("viewport row after scrolling = %d, want less than the %d it was placed at", got, startRow)
	}
	if moved.Seq != 3 {
		t.Errorf("update seq = %d, want 3: the scroll's own chunk", moved.Seq)
	}
}
