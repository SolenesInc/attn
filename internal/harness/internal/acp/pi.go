package acp

import (
	"cmp"
	"embed"
	"encoding/json"
	"fmt"
	"path/filepath"

	"github.com/victorarias/attn/internal/embedfiles"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/launchenv"
)

//go:embed pi
var piFiles embed.FS

const (
	piACPCommandEnv = "PI_ACP_PI_COMMAND"
	piCommandEnv    = "ATTN_PI_COMMAND"
	piLaunchEnv     = "ATTN_PI_LAUNCH"
	piLauncher      = "pi/launch.sh"
)

type piLaunch struct {
	Name         string `json:"name"`
	URL          string `json:"url"`
	Description  string `json:"description"`
	Instructions string `json:"instructions"`
}

func (h *Harness) withPiExtension(env []string, attn harness.AgentTools, instructions string) ([]string, error) {
	if err := embedfiles.Install(h.host.DataDir(), piFiles, 0o755); err != nil {
		return nil, fmt.Errorf("install attn's Pi extension: %w", err)
	}
	launch, err := json.Marshal(piLaunch{Name: attn.Name, URL: attn.URL, Description: attn.Description, Instructions: instructions})
	if err != nil {
		return nil, err
	}
	return launchenv.MergeEnvironment(env, []string{
		piACPCommandEnv + "=" + filepath.Join(h.host.DataDir(), piLauncher),
		piCommandEnv + "=" + cmp.Or(launchenv.Lookup(env, piACPCommandEnv), h.def.PiCommand),
		piLaunchEnv + "=" + string(launch),
	}), nil
}
