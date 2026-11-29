package builtin

import (
	"encoding/json"
	"fmt"
	"io/fs"
	"testing"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/claude"
	"github.com/victorarias/attn/internal/harness/internal/codex"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/prompttest"
)

func TestLegacyPromptCompatibility(t *testing.T) {
	out := map[string]string{}
	for mask := 0; mask < 16; mask += 2 {
		for _, resume := range []bool{false, true} {
			req := harness.LaunchRequest{Terminal: "session-id", Dir: "/tmp/work", InitialPrompt: "Task λ {{literal}}\nsecond line", Guidance: prompts.Launch{Garden: mask&4 != 0}}
			if mask&2 != 0 {
				req.Guidance.SelfReportPullRequests = true
			}
			if mask&8 != 0 {
				req.Guidance.Crew = "Crew λ {{literal}}"
			}
			if resume {
				req.Conversation = "resume-id"
			}
			for _, tc := range []struct {
				name string
				args func(harness.LaunchRequest) []string
			}{
				{name: "claude", args: func(r harness.LaunchRequest) []string { return claude.BuildArgsForPromptTest(r, "{}") }},
				{name: "codex", args: func(r harness.LaunchRequest) []string {
					return codex.BuildArgsForPromptTest(r, "/tmp/attn.sock", "/tmp/attn")
				}},
			} {
				raw, err := json.Marshal(tc.args(req))
				if err != nil {
					t.Fatal(err)
				}
				out[fmt.Sprintf("%s/%d/%t", tc.name, mask, resume)] = string(raw)
			}
		}
	}
	for system, instructionsPath := range map[string]string{"": "", " System λ {{literal}} ": "/tmp/run/attn-instructions.md"} {
		request := headless.TaskRequest{Prompt: "User message {{literal}}", SystemPrompt: system, WorkDir: "/tmp/run", Model: "model", DisableTools: true}
		for name, args := range map[string][]string{"claude": claude.HeadlessArgs(request, instructionsPath), "codex": codex.HeadlessArgs(request, 0, instructionsPath)} {
			raw, err := json.Marshal(args)
			if err != nil {
				t.Fatal(err)
			}
			out["headless/"+name+"/"+system] = string(raw)
		}
	}
	err := fs.WalkDir(prompts.AttnSkillFiles(), "attn_skill", func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if entry.IsDir() {
			return nil
		}
		raw, err := fs.ReadFile(prompts.AttnSkillFiles(), path)
		out[path] = string(raw)
		return err
	})
	if err != nil {
		t.Fatal(err)
	}
	prompttest.Equal(t, "agent-delivery", out)
}
