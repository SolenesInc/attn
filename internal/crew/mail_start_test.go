package crew

import (
	"strings"
	"testing"
	"time"
)

func TestMailStartLedger(t *testing.T) {
	now := time.Date(2026, 8, 14, 22, 0, 0, 0, time.UTC)
	window := 12 * time.Hour
	cases := []struct {
		name    string
		limit   int
		stamps  []time.Time
		kept    int
		refusal []string
	}{
		{
			name:   "wakes outside the window no longer count",
			limit:  2,
			stamps: []time.Time{now.Add(-30 * time.Hour), now.Add(-11 * time.Hour)},
			kept:   2,
		},
		{
			name:   "a wake exactly one window ago has aged out",
			limit:  1,
			stamps: []time.Time{now.Add(-window)},
			kept:   1,
		},
		{
			name:    "the limit reached inside the window refuses and names the settings",
			limit:   2,
			stamps:  []time.Time{now.Add(-2 * time.Hour), now.Add(-time.Hour)},
			kept:    2,
			refusal: []string{"Trellis", "crew.mail_start_limit=2", "crew.mail_start_window_seconds=43200", "attn did not start another"},
		},
		{
			name:    "a zero limit turns autonomous wakes off",
			limit:   0,
			kept:    0,
			refusal: []string{"turned off", "crew.mail_start_limit=0"},
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			kept, err := MailStartLedger{Limit: tc.limit, Window: window, Stamps: tc.stamps}.Allows("Trellis", now)
			if len(kept) != tc.kept {
				t.Fatalf("kept %d stamps (%v), want %d", len(kept), kept, tc.kept)
			}
			for _, at := range kept {
				if !at.After(now.Add(-window)) {
					t.Errorf("a stamp from %s survived a %s window", at, window)
				}
			}
			if tc.refusal == nil {
				if err != nil {
					t.Fatalf("Allows() refused: %v", err)
				}
				if !kept[len(kept)-1].Equal(now) {
					t.Fatalf("the newest kept stamp is %s, want this wake at %s", kept[len(kept)-1], now)
				}
				return
			}
			if err == nil {
				t.Fatal("Allows() let the wake through")
			}
			for _, want := range tc.refusal {
				if !strings.Contains(err.Error(), want) {
					t.Errorf("the refusal %q does not name %q", err, want)
				}
			}
		})
	}
}
