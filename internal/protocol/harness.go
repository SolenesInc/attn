package protocol

func (a *HarnessAdapter) Available() bool {
	return a != nil && a.Installation != HarnessInstallationMissing
}
