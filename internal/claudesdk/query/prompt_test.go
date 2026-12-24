package query_test

import (
	"context"
	"encoding/json"
	"slices"
	"strings"
	"testing"
	"testing/synctest"

	"github.com/victorarias/attn/internal/claudesdk"
	"github.com/victorarias/attn/internal/claudesdk/query"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/portdriver"
)

const answersInitialize = `{"type":"control_response","response":{"subtype":"success","request_id":"","response":{}}}`

// TestAPromptFollowsItsClaimWhenTheCLIEndsTheClaim: the CLI ends the query as soon as it reads the claim, and still
// receives the prompt that Claim sent with it, as from the SDK (lifecycle/spare-scalar-line-during-claim).
func TestAPromptFollowsItsClaimWhenTheCLIEndsTheClaim(t *testing.T) {
	scalar := "42"
	for _, tc := range []struct {
		name string
		ends sdkparity.CLIStep
	}{
		{"with a line that is no frame", sdkparity.CLIStep{EmitRaw: &scalar}},
		{"by refusing it", sdkparity.CLIStep{Answer: json.RawMessage(`{"type":"control_response","response":{"subtype":"error","request_id":"","error":"cwd_not_found: no such folder"}}`)}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			sc := sdkparity.Scenario{Name: t.Name(), CLI: &sdkparity.CLIScript{Steps: []sdkparity.CLIStep{
				{Expect: "control_request/initialize"},
				{Answer: json.RawMessage(answersInitialize)},
				{Expect: "control_request/claim_session"},
				tc.ends,
			}}}
			home := t.TempDir()
			synctest.Test(t, func(t *testing.T) {
				cli := fakeagent.ScriptClaude(sc)
				spare, err := query.Prewarm(context.Background(), query.PrewarmParams{
					HostEnv: append(portdriver.HostEnv(sc), "CLAUDE_CONFIG_DIR="+home),
					Spawn:   spawnOn(cli),
				})
				if err != nil {
					t.Fatal(err)
				}
				q, err := spare.Claim(query.Text(strings.Repeat("a", longPrompt)), claudesdk.ClaimOptions{Cwd: "/"})
				if err != nil {
					t.Fatal(err)
				}
				<-q.Done()
				if got := received(cli); !slices.Equal(got, []string{"control_request/initialize", "control_request/claim_session", "user"}) {
					t.Errorf("the CLI received %v, want the prompt after the claim", got)
				}
			})
		})
	}
}

// longPrompt takes so long to encode that a port which encodes it after it stepped the claim, or after it began to
// read the CLI, reads the CLI's line first: 899 of 900 runs, on 1, 4 and 22 CPUs, with and without -race (1 MB: 118
// of 180).
const longPrompt = 8 << 20

// TestStartSendsThePromptToACLIThatFailsAtOnce: a CLI whose first line is no frame still receives the prompt.
func TestStartSendsThePromptToACLIThatFailsAtOnce(t *testing.T) {
	scalar := "42"
	sc := sdkparity.Scenario{Name: t.Name(), CLI: &sdkparity.CLIScript{Steps: []sdkparity.CLIStep{{EmitRaw: &scalar}}}}
	synctest.Test(t, func(t *testing.T) {
		cli := fakeagent.ScriptClaude(sc)
		q, err := query.Start(context.Background(), query.Params{
			Prompt:  query.Text(strings.Repeat("a", longPrompt)),
			HostEnv: portdriver.HostEnv(sc),
			Spawn:   spawnOn(cli),
		})
		if err != nil {
			t.Fatal(err)
		}
		<-q.Done()
		if got := received(cli); !slices.Equal(got, []string{"control_request/initialize", "user"}) {
			t.Errorf("the CLI received %v, want initialize and the prompt", got)
		}
	})
}

func received(cli *fakeagent.ClaudeCLI) []string {
	var kinds []string
	for _, e := range cli.Recording(nil).Wire {
		if e.Dir == sdkparity.DirIn {
			kinds = append(kinds, sdkparity.FrameKind(e.Line))
		}
	}
	return kinds
}
