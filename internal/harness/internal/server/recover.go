package server

import (
	"context"

	"github.com/victorarias/attn/internal/harness"
)

// RecoverProcesses reconnects to the server terminal of every profile this machine serves and removes the
// adapter's local terminals that no such profile owns. A profile this machine serves is a listed profile, or one
// known only through a session the adapter launched here, such as an outpost's. reconnect runs for each profile whose
// terminal is live, missing for each whose terminal is not.
func RecoverProcesses(ctx context.Context, h harness.Host, name string,
	terminal func(profile string) harness.TerminalID,
	launched func(harness.SessionID) bool,
	reconnect func(ctx context.Context, profile string) error,
	missing func(profile string),
) {
	terminals := h.Terminals()
	live := terminals.Live(ctx)
	profiles, err := h.Profiles().List()
	if err != nil {
		h.Logf("%s: %v", name, err)
		return
	}
	known := make(map[string]bool, len(profiles))
	for _, profile := range profiles {
		known[profile] = true
	}
	for _, session := range h.Sessions().List() {
		if !known[session.ProfileID] && launched(session.ID) {
			profiles = append(profiles, session.ProfileID)
			known[session.ProfileID] = true
		}
	}
	owned := make(map[harness.TerminalID]bool, len(profiles))
	for _, profile := range profiles {
		owned[terminal(profile)] = true
		if _, running := live[terminal(profile)]; !running {
			missing(profile)
			continue
		}
		if err := reconnect(ctx, profile); err != nil {
			h.Logf("%s: reconnect to the server of profile %s: %v", name, profile, err)
		}
	}
	for t := range terminals.LocalLive(ctx) {
		if terminals.Owned(t) && !owned[t] {
			if err := terminals.Remove(ctx, t); err != nil {
				h.Logf("%s: remove server terminal %s without an owning profile: %v", name, t, err)
			}
		}
	}
}

// RecoverViews reopens each saved view of kind whose terminal is live and forgets the others.
func RecoverViews(ctx context.Context, h harness.Host, name, kind string, reopen func(harness.TerminalView) error) {
	live := h.Terminals().Live(ctx)
	views, err := h.Records().TerminalViews(kind)
	if err != nil {
		h.Logf("%s: %v", name, err)
		return
	}
	for _, v := range views {
		if _, running := live[v.Terminal]; !running {
			if err := h.Records().DeleteTerminalView(v.Terminal); err != nil {
				h.Logf("%s: %v", name, err)
			}
			continue
		}
		if err := reopen(v); err != nil {
			h.Logf("%s: %v", name, err)
		}
	}
}
