package protocol

func (h Harness) Adapter(kind SessionKind) *HarnessAdapter {
	if kind == SessionKindChat {
		return h.Chat
	}
	return h.Terminal
}

func (a *HarnessAdapter) Available() bool {
	return a != nil && a.Installation != HarnessInstallationMissing
}

func (h Harness) Available() bool {
	return h.Terminal.Available() || h.Chat.Available()
}
