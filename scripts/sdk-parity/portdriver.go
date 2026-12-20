package main

import (
	"encoding/json"
	"fmt"
	"os"

	"github.com/victorarias/attn/internal/sdkparity"
	"github.com/victorarias/attn/internal/sdkparity/corpus"
	"github.com/victorarias/attn/internal/sdkparity/portdriver"
)

const portDriverCommand = "port-driver"

// portDriver is the port's side of a run: it reads the run.json the node driver reads, drives the Go port through
// the scenario against the run's claude, and writes the same channel files. It runs in the run's work folder, outside
// the repository, so it reads the manifest embedded in corpus.
func portDriver(args []string) error {
	if len(args) != 1 {
		return fmt.Errorf("usage: sdk-parity %s <run.json>", portDriverCommand)
	}
	data, err := os.ReadFile(args[0])
	if err != nil {
		return err
	}
	var run driverRun
	if err := json.Unmarshal(data, &run); err != nil {
		return err
	}
	scenario, err := os.ReadFile(run.Scenario)
	if err != nil {
		return err
	}
	m, err := corpus.Manifest()
	if err != nil {
		return err
	}
	sc, err := sdkparity.ParseScenario(run.Scenario, scenario, m)
	if err != nil {
		return err
	}
	mcp := map[string]json.RawMessage{}
	for name, entry := range run.MCPServers {
		if mcp[name], err = json.Marshal(entry); err != nil {
			return err
		}
	}
	out, err := portdriver.Drive(sc, portdriver.Host{Executable: run.Executable, Cwd: run.Cwd, Env: os.Environ(), API: run.API, MCPServers: mcp, Processes: run.Processes})
	if werr := portdriver.WriteChannels(run.Out, out); werr != nil {
		return werr
	}
	return err
}
