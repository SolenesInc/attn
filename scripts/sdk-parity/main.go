package main

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
)

const usage = `usage: sdk-parity <command>

  check [-j N] [--state path] [sdk-version]  check whether an SDK release (newest on npm by default) changed anything for attn; exits 0 (no new finding), 3 (new finding), or 1 (error)
  upgrade [-j N] <sdk-version>               move the pin to an SDK release, record only scenarios that differ, rebuild manifest/sweep/transcripts, and list rows to classify
  verify [-j N]                              verify the port at the current pin: Rust tests, port replay, Go corpus tests, SDK replay, sweep, live on pinned and floor CLIs, and oldest-sdk
  fetch [sdk-version]                        download an SDK release, its CLI, the pinned TypeScript compiler and the changelog clone into the cache
  record [-j N] [family/name ...]            record scenarios with the reference on the pinned CLI (2 parallel runs); every scenario when none is named
  compare [--tier replay|chat-replay|live|accounts] want got  compare two recordings and print each difference
  manifest <sdk-version>                     build corpus/manifest.json from the SDK's declarations, package metadata, CHANGELOG and the recordings
  status [--family f] [--rows]               count manifest rows by status, unexercised planned rows and scenarios in force, per family
  replay-ts [--sdk v] [-j N] [family/name ...]  replay an SDK release against each committed recording through the player; every recording when none is named
  timings [--runs N] [--env K=V] family/name run the reference N times and print each lifecycle event's time and the window it derives
  probes [--manifest path] [--out dir]       write the rule probes the manifest calls for into the scenario folders; delete those it no longer does
  sweep                                      run every Options value and every pair of fields through the reference (forward order) into corpus/sweep.jsonl
  transcripts [case.json ...]                run the functions that read transcripts over each made-up case with the reference and the Rust port, write the reference's answers into corpus/transcripts, and compare
  fixture family/name ...                    record the pinned CLI's answers to control requests the reference never sends, two identical runs
  account-answers                            record the pinned CLI's initialize account, with a made-up claude.ai sign-in and signed out, for the fake claude
  live [--family f] [--cli path] [-j N] [family/name ...]  run the reference and the Rust port in parallel on the pinned CLI (real-CLI scenarios in force by default) and compare every live channel
  accounts --port-driver path [--out dir] [family/name ...]  run the reference and the Rust port on the pinned CLI against Anthropic's API, only in the GitHub job sdk-parity-accounts.yml; every scenario tagged live when none is named
  oldest-sdk [--cli path]                    print the oldest SDK the pinned CLI, or the one --cli names, serves; fail when the pin is below it

Linked as "claude", the binary is the tap: it reads tap.json beside the link.
Linked as "fake-mcp", it serves a scenario's stdio MCP server: fake-mcp <name> <server.json>.
Linked as "claude-sweep", it is the CLI the sweep's SDK starts: it reads sweep-cli.json beside the link.`

type exitError struct {
	code int
	err  error
}

func (e exitError) Error() string {
	if e.err == nil {
		return ""
	}
	return e.err.Error()
}

func (e exitError) Unwrap() error { return e.err }

func main() {
	switch filepath.Base(os.Args[0]) {
	case "claude":
		os.Exit(tap(os.Args[1:]))
	case fakeMCPName:
		os.Exit(fakeMCP(os.Args[1:]))
	case sweepCLIName:
		os.Exit(sweepCLI())
	}
	if len(os.Args) < 2 {
		fail(usage)
	}
	var err error
	switch os.Args[1] {
	case "check":
		err = checkCommand(os.Args[2:])
	case "upgrade":
		err = upgradeCommand(os.Args[2:])
	case "verify":
		err = verifyCommand(os.Args[2:])
	case "fetch":
		err = fetchCommand(os.Args[2:])
	case "record":
		err = recordCommand(os.Args[2:])
	case "compare":
		err = compareCommand(os.Args[2:])
	case "manifest":
		err = manifestCommand(os.Args[2:])
	case "status":
		err = statusCommand(os.Args[2:])
	case "replay-ts":
		err = replayCommand(os.Args[2:])
	case "timings":
		err = timingsCommand(os.Args[2:])
	case "probes":
		err = probesCommand(os.Args[2:])
	case "sweep":
		err = sweepCommand(os.Args[2:])
	case "transcripts":
		err = transcriptsCommand(os.Args[2:])
	case "fixture":
		err = fixtureCommand(os.Args[2:])
	case "account-answers":
		err = accountAnswersCommand(os.Args[2:])
	case "live":
		err = liveCommand(os.Args[2:])
	case "accounts":
		err = accountsCommand(os.Args[2:])
	case "oldest-sdk":
		err = oldestSDKCommand(os.Args[2:])
	case "help", "-h", "--help":
		fmt.Println(usage)
		return
	default:
		fail("unknown command " + os.Args[1] + "\n" + usage)
	}
	if err != nil {
		var ee exitError
		if errors.As(err, &ee) {
			if ee.err != nil {
				fmt.Fprintln(os.Stderr, ee.err.Error())
			}
			os.Exit(ee.code)
		}
		fail(err.Error())
	}
}

func fail(message string) {
	fmt.Fprintln(os.Stderr, message)
	os.Exit(2)
}
