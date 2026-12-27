package who

import "github.com/victorarias/attn/internal/protocol"

type kind uint8

const (
	session kind = iota + 1
	member
	tenderOf
	user
	attn
	supervisor
)

type ref struct {
	kind kind
	id   string
}

type Actor struct{ actor ref }
type Address struct{ address ref }

func ToSession(id protocol.SessionID) Address { return Address{ref{session, string(id)}} }
func ToTenderOf(seedID string) Address        { return Address{ref{tenderOf, seedID}} }

func (a Actor) IsZero() bool   { return a.actor.kind == 0 }
func (a Address) IsZero() bool { return a.address.kind == 0 }

func (a Address) TenderOf() (string, bool) {
	if a.address.kind == tenderOf {
		return a.address.id, true
	}
	return "", false
}
