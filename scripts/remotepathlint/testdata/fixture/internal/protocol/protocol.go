package protocol

type Session struct{ Directory string }

type SessionLedgerEntry struct{ Directory string }

type SpawnSessionMessage struct{ Cwd string }

type CheckoutInspection struct {
	Cwd         string
	Exists      bool
	IsDirectory bool
}
