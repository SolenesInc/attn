package harness

import (
	"encoding/json"
	"net/http"
)

type CallerResolver interface {
	OwnsCredential(subject string) bool
	Authenticate(subject string, header http.Header) (s SessionID, who string, perCall bool, err error)
	IdentifyCall(subject string, meta json.RawMessage) (s SessionID, who string, refusal *Refusal)
	ResolveCaller(caller string) (s SessionID, view TerminalID, profile string, ours bool)
}

type Refusal struct{ Code, Message, Fix string }
