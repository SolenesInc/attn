package opencode

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
)

// endpoint is a running server's address, the password it was started with and the executable it runs.
type endpoint struct {
	URL      string
	Password string
	Binary   string
}

var errNotFound = errors.New("not found")

func (e endpoint) call(ctx context.Context, method, path string, query url.Values, body, out any) error {
	var payload io.Reader
	if body != nil {
		data, err := json.Marshal(body)
		if err != nil {
			return err
		}
		payload = bytes.NewReader(data)
	}
	target := strings.TrimRight(e.URL, "/") + path
	if len(query) > 0 {
		target += "?" + query.Encode()
	}
	req, err := http.NewRequestWithContext(ctx, method, target, payload)
	if err != nil {
		return err
	}
	req.SetBasicAuth(serverUser, e.Password)
	if body != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	data, err := io.ReadAll(io.LimitReader(resp.Body, maxResponse))
	if err != nil {
		return err
	}
	switch {
	case resp.StatusCode == http.StatusNotFound:
		return errNotFound
	case resp.StatusCode == http.StatusUnauthorized:
		return errors.New("the server refused attn's password")
	case resp.StatusCode/100 != 2:
		return fmt.Errorf("%s %s: HTTP %d: %s", method, path, resp.StatusCode, strings.TrimSpace(string(data)))
	}
	if out == nil {
		return nil
	}
	return json.Unmarshal(data, out)
}

// maxResponse is a tripwire far past any answer a healthy server gives.
const maxResponse = 64 << 20

const serverUser = "opencode"

type modelRef struct {
	ProviderID string `json:"providerID"`
	ID         string `json:"id"`
	Variant    string `json:"variant,omitempty"`
}

type location struct {
	Directory string `json:"directory"`
}

type sessionInfo struct {
	ID       string `json:"id"`
	ParentID string `json:"parentID,omitempty"`
	Fork     *struct {
		SessionID string `json:"sessionID"`
	} `json:"fork,omitempty"`
	Model    *modelRef `json:"model,omitempty"`
	Location location  `json:"location"`
	Metadata struct {
		Attn string `json:"attn,omitempty"`
	} `json:"metadata"`
}

type createSession struct {
	ID       string            `json:"id"`
	Location location          `json:"location"`
	Model    *modelRef         `json:"model,omitempty"`
	Metadata map[string]string `json:"metadata"`
}

func (e endpoint) session(ctx context.Context, id string) (sessionInfo, error) {
	var out struct{ Data sessionInfo }
	err := e.call(ctx, http.MethodGet, "/api/session/"+url.PathEscape(id), nil, nil, &out)
	return out.Data, err
}

func (e endpoint) createSession(ctx context.Context, req createSession) (sessionInfo, error) {
	var out struct{ Data sessionInfo }
	err := e.call(ctx, http.MethodPost, "/api/session", nil, req, &out)
	return out.Data, err
}

type message struct {
	ID     string `json:"id"`
	Text   string `json:"text"`
	Resume bool   `json:"resume"`
}

func (e endpoint) synthetic(ctx context.Context, session string, m message) error {
	return e.call(ctx, http.MethodPost, "/api/session/"+url.PathEscape(session)+"/synthetic", nil, m, nil)
}

func (e endpoint) prompt(ctx context.Context, session string, m message) error {
	return e.call(ctx, http.MethodPost, "/api/session/"+url.PathEscape(session)+"/prompt", nil, m, nil)
}

type serverModel struct {
	ID         string `json:"id"`
	ProviderID string `json:"providerID"`
	Name       string `json:"name"`
	Family     string `json:"family"`
	Variants   []struct {
		ID string `json:"id"`
	} `json:"variants"`
}

func (e endpoint) models(ctx context.Context) ([]serverModel, error) {
	var out struct{ Data []serverModel }
	err := e.call(ctx, http.MethodGet, "/api/model", nil, nil, &out)
	return out.Data, err
}
