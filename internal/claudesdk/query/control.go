package query

import (
	"encoding/json"
	"strconv"

	"github.com/victorarias/attn/internal/claudesdk"
)

// InitializationResult, AccountInfo, SupportedCommands, SupportedModels and SupportedAgents read the CLI's initialize
// answer, waiting for it if it has not come; they still answer from it after the query ended.
func (q *Query) InitializationResult() (claudesdk.InitializeResult, error) {
	return readAs[claudesdk.InitializeResult](q, "initializationResult")
}

// Reinitialize sends the initialize request again and returns the CLI's fresh answer.
func (q *Query) Reinitialize() (claudesdk.InitializeResult, error) {
	return callAs[claudesdk.InitializeResult](q, "reinitialize")
}

func (q *Query) AccountInfo() (claudesdk.AccountInfo, error) {
	return readAs[claudesdk.AccountInfo](q, "accountInfo")
}

func (q *Query) SupportedCommands() ([]claudesdk.SlashCommand, error) {
	return readAs[[]claudesdk.SlashCommand](q, "supportedCommands")
}

func (q *Query) SupportedModels() ([]claudesdk.ModelInfo, error) {
	return readAs[[]claudesdk.ModelInfo](q, "supportedModels")
}

func (q *Query) SupportedAgents() ([]claudesdk.AgentInfo, error) {
	return readAs[[]claudesdk.AgentInfo](q, "supportedAgents")
}

// ReadFile reads a file through the CLI, which resolves path against its cwd and applies the Read tool's permission
// rules; nil when the CLI refuses, the file is missing, or the query closed first.
func (q *Query) ReadFile(path string, options claudesdk.ReadFileOptions) *claudesdk.ReadFileResponse {
	file, err := callAs[*claudesdk.ReadFileResponse](q, "readFile", path, options)
	if err != nil {
		return nil
	}
	return file
}

func (q *Query) UsageExperimental_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET(options claudesdk.UsageOptions) (claudesdk.UsageReport, error) {
	return callAs[claudesdk.UsageReport](q, "usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET", options)
}

// SetModel switches the model for the next request; an absent model goes back to the session's default.
func (q *Query) SetModel(model claudesdk.Opt[string]) error {
	var args []any
	if m, ok := model.Get(); ok {
		args = append(args, m)
	}
	_, err := q.Call("setModel", args...)
	return err
}

// SetMaxThinkingTokens sets the thinking budget, null clearing it; an absent thinkingDisplay keeps the display mode.
func (q *Query) SetMaxThinkingTokens(maxThinkingTokens claudesdk.Null[int64], thinkingDisplay claudesdk.Null[string]) error {
	args := []any{maxThinkingTokens}
	if !thinkingDisplay.IsZero() {
		args = append(args, thinkingDisplay)
	}
	_, err := q.Call("setMaxThinkingTokens", args...)
	return err
}

// SeedReadState tells the CLI its caller saw path as it was at mtime, in whole milliseconds, so an Edit of it runs.
func (q *Query) SeedReadState(path string, mtime int64) error {
	_, err := q.Call("seedReadState", path, mtime)
	return err
}

// Settings asks the CLI which model and effort are in force. It is an attn addition: the CLI answers get_settings,
// but no TypeScript Query method sends it.
func (q *Query) Settings() (claudesdk.AppliedSettings, error) {
	r := q.settle(func(ref string) error {
		if q.ended {
			return claudesdk.ErrClosed
		}
		q.state = claudesdk.Step(q.state, claudesdk.Call{At: now(), Ref: ref, Request: claudesdk.GetSettingsRequest{}}, effects{q})
		return nil
	})
	if r.Err != nil {
		return claudesdk.AppliedSettings{}, r.Err
	}
	return claudesdk.ReadAppliedSettings(r.Value)
}

// readAs runs a method that reads the initialize answer on the core even after the query ended, where Call refuses,
// because the core answers it at once from the answer it keeps (lifecycle/call-after-end).
func readAs[T any](q *Query, method string) (T, error) {
	var v T
	m, _ := claudesdk.Method(method)
	r := q.settle(func(ref string) error {
		s, err := claudesdk.CallMethod(q.state, m, ref, nil, effects{q})
		q.state = s
		return err
	})
	if r.Err != nil {
		return v, r.Err
	}
	raw, err := m.Result(r.Value)
	if err != nil || raw == nil {
		return v, err
	}
	err = json.Unmarshal(raw, &v)
	return v, err
}

// settle issues a call on the core with the query locked and waits for the Resolve that answers its ref.
func (q *Query) settle(issue func(ref string) error) claudesdk.Resolve {
	answer := make(chan claudesdk.Resolve, 1)
	q.mu.Lock()
	q.refs++
	ref := strconv.FormatUint(q.refs, 10)
	q.waiting[ref] = answer
	if err := issue(ref); err != nil {
		delete(q.waiting, ref)
		q.mu.Unlock()
		return claudesdk.Resolve{Ref: ref, Err: err}
	}
	q.issuedCall()
	q.mu.Unlock()
	return <-answer
}

func callAs[T any](q *Query, method string, args ...any) (T, error) {
	var v T
	raw, err := q.Call(method, args...)
	if err != nil {
		return v, err
	}
	if raw == nil {
		return v, nil
	}
	err = json.Unmarshal(raw, &v)
	return v, err
}
