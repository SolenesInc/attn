package garden

import (
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/who"
)

func TestAWaitTakesANoteAndExactlyOneDeadlineInTheFuture(t *testing.T) {
	now := time.Date(2026, 11, 4, 14, 0, 0, 0, time.UTC)
	cases := []struct {
		name    string
		in      WaitRequest
		want    time.Time
		refusal string
	}{
		{name: "in", in: WaitRequest{Note: "merge", In: "2h30m"}, want: now.Add(150 * time.Minute)},
		{name: "at", in: WaitRequest{Note: "merge", At: "2026-11-04T15:20:00+01:00"}, want: now.Add(20 * time.Minute)},
		{name: "no deadline", in: WaitRequest{Note: "merge"}, refusal: "a wait needs a deadline"},
		{name: "blank deadline", in: WaitRequest{Note: "merge", In: " ", At: " "}, refusal: "a wait needs a deadline"},
		{name: "both", in: WaitRequest{Note: "merge", In: "2h", At: "2026-11-04T16:00:00Z"}, refusal: "pass --in or --at, not both"},
		{name: "zero in", in: WaitRequest{Note: "merge", In: "0s"}, refusal: "--in takes a positive duration"},
		{name: "negative in", in: WaitRequest{Note: "merge", In: "-5m"}, refusal: "--in takes a positive duration"},
		{name: "unparsable in", in: WaitRequest{Note: "merge", In: "soon"}, refusal: "--in takes a positive duration"},
		{name: "unparsable at", in: WaitRequest{Note: "merge", At: "tomorrow"}, refusal: "--at takes an RFC3339 time"},
		{name: "at now", in: WaitRequest{Note: "merge", At: "2026-11-04T14:00:00Z"}, refusal: "has already passed"},
		{name: "past at", in: WaitRequest{Note: "merge", At: "2026-11-04T13:00:00Z"}, refusal: "has already passed"},
		{name: "no note", in: WaitRequest{Note: "  ", In: "2h"}, refusal: "a wait needs a note"},
		{name: "note too long", in: WaitRequest{Note: strings.Repeat("x", MaxWaitNoteBytes+1), In: "2h"}, refusal: "the limit is"},
		{name: "waits on itself", in: WaitRequest{Note: "merge", In: "2h", SeedCloses: []string{"s-aaaaaa"}}, refusal: "cannot wait for itself"},
		{name: "invalid seed-closes id", in: WaitRequest{Note: "merge", In: "2h", SeedCloses: []string{"not a seed"}}, refusal: "not a seed"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			wait, err := ParseWait("s-aaaaaa", tc.in, who.User(), now)
			if tc.refusal != "" {
				if err == nil || !strings.Contains(err.Error(), tc.refusal) {
					t.Fatalf("ParseWait(%+v) = %+v, %v; want a refusal containing %q", tc.in, wait, err, tc.refusal)
				}
				return
			}
			if err != nil || !wait.Deadline.Equal(tc.want) {
				t.Fatalf("ParseWait(%+v) = %+v, %v; want deadline %s", tc.in, wait, err, tc.want)
			}
		})
	}
}
