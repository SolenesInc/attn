package main

import (
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"path/filepath"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
	"golang.org/x/mod/semver"
)

// oldestSDKCommand asks a CLI for the oldest SDK it serves, with get_binary_version, which the SDK never sends, and
// fails when the pin is below it (D17).
func oldestSDKCommand(args []string) error {
	flags := flag.NewFlagSet("oldest-sdk", flag.ContinueOnError)
	cliPath := flags.String("cli", "", "ask this claude in place of the pinned CLI")
	if err := flags.Parse(args); err != nil {
		return err
	}
	if flags.NArg() > 0 {
		return errors.New("usage: sdk-parity oldest-sdk [--cli path]")
	}
	p, err := readPin()
	if err != nil {
		return err
	}
	f, versionDir, err := requireFetched(p)
	if err != nil {
		return err
	}
	cli := "CLI " + f.CLI
	if *cliPath != "" {
		if f.CLI, err = isolatedVersion(*cliPath); err != nil {
			return err
		}
		cli = "CLI " + f.CLI + " at " + *cliPath
	}
	answer, err := binaryVersion(f, versionDir, *cliPath)
	if err != nil {
		return err
	}
	if answer.OldestDesktopSDK == "" {
		return fmt.Errorf("%s answered get_binary_version with no oldestDesktopSdk", cli)
	}
	if semver.Compare("v"+p.SDK, "v"+answer.OldestDesktopSDK) < 0 {
		return fmt.Errorf("%s serves SDKs from %s, and the pin, SDK %s, is below it", cli, answer.OldestDesktopSDK, p.SDK)
	}
	fmt.Printf("%s serves SDKs from %s; the pin, SDK %s, is not below it\n", cli, answer.OldestDesktopSDK, p.SDK)
	return nil
}

type binaryVersionAnswer struct {
	Version          string `json:"version"`
	OldestDesktopSDK string `json:"oldestDesktopSdk"`
}

const binaryVersionRequest = "oldest-sdk-1"

func binaryVersion(f fetched, versionDir, cli string) (binaryVersionAnswer, error) {
	spec := fixtureSpec{Send: []json.RawMessage{json.RawMessage(`{"type":"control_request","request_id":"` + binaryVersionRequest + `","request":{"subtype":"get_binary_version"}}`)}}
	spawn := sdkparity.Spawn{Argv: []string{"--output-format", "stream-json", "--verbose", "--input-format", "stream-json"}, Cwd: "<root>/work"}
	initialize := json.RawMessage(`{"request_id":"oldest-sdk-0","type":"control_request","request":{"subtype":"initialize"}}`)
	root := filepath.Join(runsDir(), "oldest-sdk-"+time.Now().Format("20060102-150405"))
	rec, _, refused, err := runFixture(spec, spawn, initialize, f, versionDir, cli, root)
	if err != nil {
		return binaryVersionAnswer{}, err
	}
	if len(refused) > 0 {
		return binaryVersionAnswer{}, fmt.Errorf("the CLI tried to reach %v; see %s", refused, filepath.Join(root, "refused-hosts.log"))
	}
	for _, line := range rec.Lines(sdkparity.DirOut) {
		var frame struct {
			Response struct {
				RequestID string              `json:"request_id"`
				Response  binaryVersionAnswer `json:"response"`
			} `json:"response"`
		}
		if sdkparity.FrameKind(line) == "control_response/success" && json.Unmarshal(line, &frame) == nil && frame.Response.RequestID == binaryVersionRequest {
			return frame.Response.Response, nil
		}
	}
	return binaryVersionAnswer{}, fmt.Errorf("the CLI never answered get_binary_version; see %s", root)
}
