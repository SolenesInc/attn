package query_test

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"syscall"
	"testing"
	"testing/synctest"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/claudesdk/query"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
	"github.com/victorarias/attn/internal/sdkparity/portdriver"
)

// TestSettingsReadsTheAppliedModelAndEffort plays the pinned CLI's answer to get_settings (fixture
// control/get-settings): after the initialize answer, Settings writes the one get_settings line the fixture holds
// and returns the model and effort in force.
func TestSettingsReadsTheAppliedModelAndEffort(t *testing.T) {
	fixture, err := sdkparity.ReadRecording(corpus.FS, "fixtures/control/get-settings")
	if err != nil {
		t.Fatal(err)
	}
	sc := sdkparity.Scenario{Name: fixture.Meta.Scenario}
	synctest.Test(t, func(t *testing.T) {
		cli := fakeagent.PlayClaude(sc, fixture)
		q, input := startOn(t, cli, sc)
		if _, err := q.InitializationResult(); err != nil {
			t.Errorf("InitializationResult: %v", err)
		}
		got, err := q.Settings()
		close(input)
		<-q.Done()
		if err != nil {
			t.Errorf("Settings: %v", err)
		}
		if got.Model != "claude-opus-5-6" || got.Effort != "medium" {
			t.Errorf("Settings = model %q effort %q, want claude-opus-5-6 and medium", got.Model, got.Effort)
		}
		if err := q.Err(); err != nil {
			t.Errorf("the query ended with %v", err)
		}
		sdkparity.Compare(t, fixture, cli.Recording(portdriver.HostEnv(sc)), sdkparity.Replay)
	})
}

// TestSettingsFailsWithTheRefusalOfACLIWithoutGetSettings: a CLI that answers get_settings with the
// unsupported-subtype error fails Settings with that refusal, and the query still ends cleanly.
func TestSettingsFailsWithTheRefusalOfACLIWithoutGetSettings(t *testing.T) {
	sc := sdkparity.Scenario{Name: "control/settings-refused", CLI: &sdkparity.CLIScript{Steps: []sdkparity.CLIStep{
		{Expect: "control_request/initialize"},
		{Answer: json.RawMessage(`{"type":"control_response","response":{"subtype":"success","request_id":"","response":{}}}`)},
		{Expect: "control_request/get_settings"},
		{Answer: json.RawMessage(`{"type":"control_response","response":{"subtype":"error","request_id":"","error":"Unsupported control request subtype: get_settings","error_code":"unsupported_request"}}`)},
	}}}
	synctest.Test(t, func(t *testing.T) {
		q, input := startOn(t, fakeagent.ScriptClaude(sc), sc)
		_, err := q.Settings()
		close(input)
		<-q.Done()
		var refused *claudesdk.ControlError
		if !errors.As(err, &refused) || refused.Code != "unsupported_request" {
			t.Errorf("Settings failed with %v, want the CLI's unsupported_request refusal", err)
		}
		if err := q.Err(); err != nil {
			t.Errorf("the query ended with %v", err)
		}
	})
}

func startOn(t *testing.T, cli *fakeagent.ClaudeCLI, sc sdkparity.Scenario) (*query.Query, chan claudesdk.UserMessage) {
	t.Helper()
	input := make(chan claudesdk.UserMessage)
	q, err := query.Start(context.Background(), query.Params{
		Prompt:  query.Messages(input),
		HostEnv: portdriver.HostEnv(sc),
		Spawn:   spawnOn(cli),
	})
	if err != nil {
		t.Fatal(err)
	}
	return q, input
}

func spawnOn(cli *fakeagent.ClaudeCLI) claudesdk.SpawnClaudeCodeProcess {
	return func(o claudesdk.SpawnOptions) (claudesdk.SpawnedProcess, error) {
		p, err := cli.Start(append([]string{o.Command}, o.Args...), o.Env, o.Cwd)
		if err != nil {
			return nil, err
		}
		return standInProcess{p}, nil
	}
}

type standInProcess struct{ p sdkparity.Process }

func (p standInProcess) Stdin() io.WriteCloser           { return p.p.Stdin() }
func (p standInProcess) Stdout() io.ReadCloser           { return p.p.Stdout() }
func (p standInProcess) Stderr() io.ReadCloser           { return p.p.Stderr() }
func (p standInProcess) Signal(sig syscall.Signal) error { return p.p.Signal(sig) }

func (p standInProcess) Wait() (claudesdk.Opt[int], string) {
	exit := p.p.Wait()
	if exit.Code != nil {
		return claudesdk.Value(*exit.Code), ""
	}
	return claudesdk.Opt[int]{}, exit.Signal
}
