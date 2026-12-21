package chat

import (
	"testing"
	"time"

	"github.com/victorarias/attn/internal/chatlog"
	"github.com/victorarias/attn/internal/setting"
)

func TestIdleCompactionRule(t *testing.T) {
	base := time.Date(2026, 12, 21, 10, 0, 0, 0, time.UTC)
	expires1h := base.Add(time.Hour)
	expires5m := base.Add(5 * time.Minute)
	good := func() idleFacts {
		return idleFacts{
			End: chatlog.End{
				Outcome:        chatlog.Answered,
				Context:        &chatlog.Context{Used: 200_000, Size: 1_000_000},
				Model:          "claude-opus-5-5",
				CacheExpiresAt: expires1h.UnixMilli(),
			},
			Idle:  true,
			Model: "claude-opus-5-5",
		}
	}

	cases := []struct {
		name   string
		mutate func(*idleFacts)
		mode   string
		now    time.Time
		wantOK bool
		wantAt time.Time
	}{
		{
			name:   "1h cache at 200,000 tokens fires 2 minutes before expiry",
			mode:   setting.ChatIdleCompactionBeforeCacheExpires,
			now:    base,
			wantOK: true,
			wantAt: base.Add(58 * time.Minute),
		},
		{
			name: "5m cache at 200,000 tokens fires 2 minutes before expiry",
			mutate: func(f *idleFacts) {
				f.End.CacheExpiresAt = expires5m.UnixMilli()
			},
			mode:   setting.ChatIdleCompactionBeforeCacheExpires,
			now:    base,
			wantOK: true,
			wantAt: base.Add(3 * time.Minute),
		},
		{
			name:   "within 2 minute lead fires immediately",
			mode:   setting.ChatIdleCompactionBeforeCacheExpires,
			now:    expires1h.Add(-30 * time.Second),
			wantOK: true,
			wantAt: expires1h.Add(-30 * time.Second),
		},
		{
			name: "below 200,000 tokens is skipped",
			mutate: func(f *idleFacts) {
				f.End.Context.Used = 199_999
			},
			mode:   setting.ChatIdleCompactionBeforeCacheExpires,
			now:    base,
			wantOK: false,
		},
		{
			name: "missing context is skipped",
			mutate: func(f *idleFacts) {
				f.End.Context = nil
			},
			mode:   setting.ChatIdleCompactionBeforeCacheExpires,
			now:    base,
			wantOK: false,
		},
		{
			name: "newest run failed is skipped",
			mutate: func(f *idleFacts) {
				f.End.Outcome = chatlog.Failed
			},
			mode:   setting.ChatIdleCompactionBeforeCacheExpires,
			now:    base,
			wantOK: false,
		},
		{
			name: "newest run interrupted is skipped",
			mutate: func(f *idleFacts) {
				f.End.Outcome = chatlog.Interrupted
			},
			mode:   setting.ChatIdleCompactionBeforeCacheExpires,
			now:    base,
			wantOK: false,
		},
		{
			name: "newest run cut short is skipped",
			mutate: func(f *idleFacts) {
				f.End.Outcome = chatlog.CutShort
			},
			mode:   setting.ChatIdleCompactionBeforeCacheExpires,
			now:    base,
			wantOK: false,
		},
		{
			name: "no run ended yet is skipped",
			mutate: func(f *idleFacts) {
				f.End.Outcome = ""
			},
			mode:   setting.ChatIdleCompactionBeforeCacheExpires,
			now:    base,
			wantOK: false,
		},
		{
			name: "newest run was itself a compaction is skipped",
			mutate: func(f *idleFacts) {
				f.Compacted = true
			},
			mode:   setting.ChatIdleCompactionBeforeCacheExpires,
			now:    base,
			wantOK: false,
		},
		{
			name: "not idle (open run, stored input, waiting approval, or background task) is skipped",
			mutate: func(f *idleFacts) {
				f.Idle = false
			},
			mode:   setting.ChatIdleCompactionBeforeCacheExpires,
			now:    base,
			wantOK: false,
		},
		{
			name: "model changed after the run is skipped",
			mutate: func(f *idleFacts) {
				f.Model = "claude-sonnet-5-5"
			},
			mode:   setting.ChatIdleCompactionBeforeCacheExpires,
			now:    base,
			wantOK: false,
		},
		{
			name: "cache lifetime unknown is skipped",
			mutate: func(f *idleFacts) {
				f.End.CacheExpiresAt = 0
			},
			mode:   setting.ChatIdleCompactionBeforeCacheExpires,
			now:    base,
			wantOK: false,
		},
		{
			name:   "cache already expired at exact expiry is skipped",
			mode:   setting.ChatIdleCompactionBeforeCacheExpires,
			now:    expires1h,
			wantOK: false,
		},
		{
			name:   "cache already past expiry is skipped",
			mode:   setting.ChatIdleCompactionBeforeCacheExpires,
			now:    expires1h.Add(time.Second),
			wantOK: false,
		},
		{
			name:   "setting on_return is skipped",
			mode:   setting.ChatIdleCompactionOnReturn,
			now:    base,
			wantOK: false,
		},
		{
			name:   "setting never is skipped",
			mode:   setting.ChatIdleCompactionNever,
			now:    base,
			wantOK: false,
		},
		{
			name:   "flag off is skipped",
			mode:   "",
			now:    base,
			wantOK: false,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			f := good()
			if tc.mutate != nil {
				tc.mutate(&f)
			}
			at, ok := idleCompaction(f, tc.mode, tc.now)
			if ok != tc.wantOK {
				t.Fatalf("idleCompaction() ok = %v, want %v (at=%v)", ok, tc.wantOK, at)
			}
			if ok && !at.Equal(tc.wantAt) {
				t.Fatalf("idleCompaction() at = %v, want %v", at, tc.wantAt)
			}
		})
	}
}

func TestReturnCompactionRule(t *testing.T) {
	base := time.Date(2026, 12, 21, 10, 0, 0, 0, time.UTC)
	expires1h := base.Add(time.Hour)
	expires5m := base.Add(5 * time.Minute)
	good := func() idleFacts {
		return idleFacts{
			End: chatlog.End{
				Outcome:        chatlog.Answered,
				Context:        &chatlog.Context{Used: 200_000, Size: 1_000_000},
				Model:          "claude-opus-5-5",
				CacheExpiresAt: expires1h.UnixMilli(),
			},
			Idle:  true,
			Model: "claude-opus-5-5",
		}
	}

	cases := []struct {
		name   string
		mutate func(*idleFacts)
		mode   string
		now    time.Time
		want   bool
	}{
		{"before_cache_expires with expired 1h cache compacts", nil, setting.ChatIdleCompactionBeforeCacheExpires, expires1h.Add(time.Second), true},
		{"on_return with expired 1h cache compacts", nil, setting.ChatIdleCompactionOnReturn, expires1h.Add(time.Second), true},
		{"on_return with expired 5m cache compacts", func(f *idleFacts) { f.End.CacheExpiresAt = expires5m.UnixMilli() }, setting.ChatIdleCompactionOnReturn, expires5m.Add(time.Second), true},
		{"never does not compact", nil, setting.ChatIdleCompactionNever, expires1h.Add(time.Second), false},
		{"flag off does not compact", nil, "", expires1h.Add(time.Second), false},
		{"warm cache does not compact", nil, setting.ChatIdleCompactionOnReturn, expires1h.Add(-time.Second), false},
		{"below 200,000 tokens does not compact", func(f *idleFacts) { f.End.Context.Used = 199_999 }, setting.ChatIdleCompactionOnReturn, expires1h.Add(time.Second), false},
		{"unknown cache lifetime does not compact", func(f *idleFacts) { f.End.CacheExpiresAt = 0 }, setting.ChatIdleCompactionOnReturn, expires1h.Add(time.Second), false},
		{"newest run already compacted does not compact", func(f *idleFacts) { f.Compacted = true }, setting.ChatIdleCompactionOnReturn, expires1h.Add(time.Second), false},
		{"not idle does not compact", func(f *idleFacts) { f.Idle = false }, setting.ChatIdleCompactionOnReturn, expires1h.Add(time.Second), false},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			f := good()
			if tc.mutate != nil {
				tc.mutate(&f)
			}
			if got := returnCompaction(f, tc.mode, tc.now); got != tc.want {
				t.Fatalf("returnCompaction() = %v, want %v", got, tc.want)
			}
		})
	}
}
