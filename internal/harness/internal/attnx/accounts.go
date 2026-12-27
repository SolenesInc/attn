package attnx

import (
	"context"
	"encoding/json"
	"fmt"
)

type account struct {
	ChatGPT *struct {
		Email string `json:"email"`
		Ended bool   `json:"ended"`
	} `json:"chatgpt"`
}

func (a account) signedIn() bool { return a.ChatGPT != nil && !a.ChatGPT.Ended }

func (a account) ended() bool { return a.ChatGPT != nil && a.ChatGPT.Ended }

const signInEnded = "The sign-in with ChatGPT has ended"

func (h *Harness) account(ctx context.Context, refresh bool) (account, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.known != nil && !refresh {
		return *h.known, nil
	}
	executable, err := h.executable()
	if err != nil {
		return account{}, err
	}
	out, err := h.host.RunBinary(ctx, executable, "account")
	if err != nil {
		return account{}, err
	}
	var a account
	if err := json.Unmarshal(out, &a); err != nil {
		return account{}, fmt.Errorf("read the account of %s: %w", executable, err)
	}
	h.known = &a
	return a, nil
}
