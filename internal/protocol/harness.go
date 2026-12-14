package protocol

// Adapter is the harness's adapter for sessions of kind, or nil when it runs in none.
func (h Harness) Adapter(kind SessionKind) *HarnessAdapter {
	if kind == SessionKindChat {
		return h.Chat
	}
	return h.Terminal
}

// Available is whether a launch may try the adapter: it exists and is installed, or still being checked.
func (a *HarnessAdapter) Available() bool {
	return a != nil && a.Installation != HarnessInstallationMissing
}

// Available is whether a launch may try one of the harness's adapters.
func (h Harness) Available() bool {
	return h.Terminal.Available() || h.Chat.Available()
}
