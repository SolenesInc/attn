package acp

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/internal/chatdef"
	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/protocol"
)

// downloadsEnv names a JSON file of downloads by harness that replaces the ones attn ships, as a test's fake server
// serves them.
const downloadsEnv = "ATTN_ACP_DOWNLOADS"

func (h *Harness) Install(ctx context.Context, cancel bool) (protocol.ChatInstallResult, error) {
	if err := h.Off(); err != nil {
		return protocol.ChatInstallResult{}, err
	}
	return h.program.Install(ctx, cancel, h.Provider)
}

func (h *Harness) Remove(context.Context) error {
	if err := h.Off(); err != nil {
		return err
	}
	return h.program.Remove()
}

func (h *Harness) pinned(context.Context, bool) (*chatdef.Download, error) {
	download := h.def.Download
	if path := os.Getenv(downloadsEnv); path != "" {
		downloads, err := readDownloads(path)
		if err != nil {
			return nil, err
		}
		download = downloads[string(h.def.ID())]
	}
	if download == nil {
		return nil, fmt.Errorf("attn has no download of %s", h.def.Harness.DisplayName)
	}
	return download, nil
}

func readDownloads(path string) (map[string]*chatdef.Download, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var downloads map[string]*chatdef.Download
	return downloads, json.Unmarshal(data, &downloads)
}

func (h *Harness) agentEnv(executable string, inAttn launchenv.Agent, attn *harness.AgentTools) []string {
	if h.def.AttnServerInEnv && attn != nil {
		inAttn.Own = []string{harness.AgentCredentialEnv + "=" + attn.Credential}
	}
	env := inAttn.Env(launchenv.MergeEnvironment(h.host.LoginEnv(), h.def.ExtraEnv(h.host.Setting, attn)))
	if path, ok := h.ownPATH(executable, env); ok {
		return launchenv.MergeEnvironment(env, []string{"PATH=" + path})
	}
	return env
}

func (h *Harness) ownPATH(executable string, env []string) (string, bool) {
	if h.def.Executable.Own == "" || executable != h.program.Path() {
		return "", false
	}
	return filepath.Dir(executable) + string(os.PathListSeparator) + launchenv.Lookup(env, "PATH"), true
}

func (h *Harness) inAttn(s harness.SessionID) launchenv.Agent {
	return launchenv.Agent{Name: string(h.def.ID()), Caller: string(harness.ChatAnchor(s)), Attn: launchenv.ActiveAttnExecutable(), Routing: h.host.SpawnRoutingEnv()}
}
