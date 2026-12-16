package opencode

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"maps"
	"net/http"
	"net/url"
	"strings"
)

// endpoint is a running server's address, the password it was started with, the executable it runs and the digest of the configuration it was started with.
type endpoint struct {
	URL      string
	Password string
	Binary   string
	Config   string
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
	Cost   float64 `json:"cost"`
	Tokens tokens  `json:"tokens"`
}

type tokens struct {
	Input     int64 `json:"input"`
	Output    int64 `json:"output"`
	Reasoning int64 `json:"reasoning"`
	Cache     struct {
		Read  int64 `json:"read"`
		Write int64 `json:"write"`
	} `json:"cache"`
}

type createSession struct {
	ID          string            `json:"id"`
	Location    location          `json:"location"`
	Model       *modelRef         `json:"model,omitempty"`
	Metadata    map[string]string `json:"metadata"`
	Permissions []rule            `json:"permissions,omitempty"`
}

type rule struct {
	Action   string `json:"action"`
	Resource string `json:"resource"`
	Effect   string `json:"effect"`
}

func everything(effect string) []rule { return []rule{{Action: "*", Resource: "*", Effect: effect}} }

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

func (e endpoint) archive(ctx context.Context, session string) error {
	return e.call(ctx, http.MethodPatch, sessionPath(session), nil, map[string]bool{"archived": true}, nil)
}

func (e endpoint) sessions(ctx context.Context, query url.Values) ([]sessionInfo, error) {
	query = maps.Clone(query)
	var all []sessionInfo
	for {
		var page struct {
			Data   []sessionInfo
			Cursor struct{ Next string }
		}
		if err := e.call(ctx, http.MethodGet, "/api/session", query, nil, &page); err != nil {
			return nil, err
		}
		all = append(all, page.Data...)
		if page.Cursor.Next == "" || len(page.Data) == 0 {
			return all, nil
		}
		query.Set("cursor", page.Cursor.Next)
	}
}

func (e endpoint) deleteSession(ctx context.Context, session string) error {
	return e.call(ctx, http.MethodDelete, sessionPath(session), nil, nil, nil)
}

type generated struct {
	Text   string  `json:"text"`
	Tokens tokens  `json:"tokens"`
	Cost   float64 `json:"cost"`
}

func (e endpoint) generate(ctx context.Context, session, prompt string) (generated, error) {
	var out struct{ Data generated }
	err := e.call(ctx, http.MethodPost, sessionPath(session, "generate"), nil, map[string]string{"prompt": prompt}, &out)
	return out.Data, err
}

type message struct {
	ID       string `json:"id"`
	Text     string `json:"text"`
	Resume   bool   `json:"resume"`
	Delivery string `json:"delivery,omitempty"`
}

func (e endpoint) synthetic(ctx context.Context, session string, m message) error {
	return e.call(ctx, http.MethodPost, "/api/session/"+url.PathEscape(session)+"/synthetic", nil, m, nil)
}

func (e endpoint) prompt(ctx context.Context, session string, m message) error {
	return e.call(ctx, http.MethodPost, "/api/session/"+url.PathEscape(session)+"/prompt", nil, m, nil)
}

func sessionPath(session string, rest ...string) string {
	return "/api/session/" + url.PathEscape(session) + strings.Join(append([]string{""}, rest...), "/")
}

// active is the conversations the server runs a turn of now.
func (e endpoint) active(ctx context.Context) (map[string]bool, error) {
	var out struct {
		Data map[string]json.RawMessage
	}
	if err := e.call(ctx, http.MethodGet, "/api/session/active", nil, nil, &out); err != nil {
		return nil, err
	}
	running := make(map[string]bool, len(out.Data))
	for id := range out.Data {
		running[id] = true
	}
	return running, nil
}

type permission struct {
	ID        string   `json:"id"`
	SessionID string   `json:"sessionID"`
	Action    string   `json:"action"`
	Resources []string `json:"resources"`
	Metadata  struct {
		Required bool `json:"required"`
	} `json:"metadata"`
}

func (p permission) detail() string {
	if len(p.Resources) == 0 {
		return p.Action
	}
	return p.Action + " " + strings.Join(p.Resources, ", ")
}

func (e endpoint) permissions(ctx context.Context, session string) ([]permission, error) {
	var out struct{ Data []permission }
	err := e.call(ctx, http.MethodGet, sessionPath(session, "permission"), nil, nil, &out)
	return out.Data, err
}

func (e endpoint) allowOnce(ctx context.Context, p permission) error {
	return e.call(ctx, http.MethodPost, sessionPath(p.SessionID, "permission", url.PathEscape(p.ID), "reply"), nil, map[string]string{"decision": "once"}, nil)
}

type form struct {
	ID        string `json:"id"`
	SessionID string `json:"sessionID"`
	Title     string `json:"title"`
}

func (e endpoint) forms(ctx context.Context, session string) ([]form, error) {
	var out struct{ Data []form }
	err := e.call(ctx, http.MethodGet, sessionPath(session, "form"), nil, nil, &out)
	return out.Data, err
}

func (e endpoint) interrupt(ctx context.Context, session string) (bool, error) {
	var out struct {
		Interrupted bool `json:"interrupted"`
	}
	err := e.call(ctx, http.MethodPost, sessionPath(session, "interrupt"), url.Values{"resume": {"false"}}, struct{}{}, &out)
	return out.Interrupted, err
}

func (e endpoint) compact(ctx context.Context, session, id string) error {
	return e.call(ctx, http.MethodPost, sessionPath(session, "compact"), nil, map[string]string{"id": id}, nil)
}

type inboxItem struct {
	ID string `json:"id"`
}

func (e endpoint) inbox(ctx context.Context, session string) ([]inboxItem, error) {
	var out struct{ Data []inboxItem }
	err := e.call(ctx, http.MethodGet, sessionPath(session, "inbox"), nil, nil, &out)
	return out.Data, err
}

// serverMessage is one entry of a conversation's history.
type serverMessage struct {
	ID      string    `json:"id"`
	Type    string    `json:"type"`
	Outcome string    `json:"outcome,omitempty"`
	Error   *runError `json:"error,omitempty"`
	Payload struct {
		Text string `json:"text"`
	} `json:"payload"`
	Text    string    `json:"text"`
	Model   *modelRef `json:"model,omitempty"`
	Content []content `json:"content"`
	Time    struct {
		Created   int64 `json:"created"`
		Completed int64 `json:"completed"`
	} `json:"time"`
}

type content struct {
	Type  string `json:"type"`
	Text  string `json:"text"`
	ID    string `json:"id"`
	Name  string `json:"name"`
	State struct {
		Status  string          `json:"status"`
		Input   json.RawMessage `json:"input"`
		Content []struct {
			Text string `json:"text"`
		} `json:"content"`
		Error json.RawMessage `json:"error"`
	} `json:"state"`
}

// said is the text of an input message.
func (m serverMessage) said() string {
	if m.Text != "" {
		return m.Text
	}
	return m.Payload.Text
}

// reply is the last text the message said.
func (m serverMessage) reply() string {
	for i := len(m.Content) - 1; i >= 0; i-- {
		if m.Content[i].Type == "text" {
			return m.Content[i].Text
		}
	}
	return ""
}

type runError struct {
	Type    string `json:"type"`
	Message string `json:"message"`
}

func (e *runError) String() string {
	if e == nil {
		return "the turn failed"
	}
	if e.Message == "" {
		return e.Type
	}
	return e.Type + ": " + e.Message
}

type messagePage struct {
	Data   []serverMessage
	Cursor struct {
		Next string `json:"next"`
	}
}

// messages reads a page of a conversation's history: order asc or desc, from cursor, of the type kinds.
func (e endpoint) messages(ctx context.Context, session, order, cursor, kind string, limit int) (messagePage, error) {
	q := url.Values{"limit": {fmt.Sprint(limit)}}
	if cursor != "" {
		q.Set("cursor", cursor)
	} else {
		q.Set("order", order)
	}
	if kind != "" {
		q.Set("type", kind)
	}
	var out messagePage
	err := e.call(ctx, http.MethodGet, sessionPath(session, "message"), q, nil, &out)
	return out, err
}

// last is the conversation's newest message of type kind, if it has one.
func (e endpoint) last(ctx context.Context, session, kind string) (serverMessage, bool, error) {
	page, err := e.messages(ctx, session, "desc", "", kind, 1)
	if err != nil || len(page.Data) == 0 {
		return serverMessage{}, false, err
	}
	return page.Data[0], true, nil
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
