package main

import (
	"fmt"
	"os"
	"path/filepath"
)

const usage = `usage: sdk-parity <command>

  fetch [sdk-version]                      download an SDK release, its CLI, the pinned TypeScript compiler and the changelog clone into the cache
  record [family/name ...]                 record scenarios with the reference on the pinned CLI; every scenario when none is named
  compare [--tier replay|chat-replay|live|accounts] want got  compare two recordings and print each difference
  manifest <sdk-version>                   build corpus/manifest.json from the SDK's declarations, package metadata, CHANGELOG and the recordings
  status [--family f] [--rows]             count manifest rows by status, unexercised planned rows and scenarios in force, per family
  replay-ts [family/name ...]              replay the reference against each committed recording through the player; every recording when none is named
  timings [--runs N] [--env K=V] family/name  run the reference N times and print each lifecycle event's time and the window it derives
  probes [--manifest path] [--out dir]     write the rule probes the manifest calls for into the scenario folders; delete those it no longer does
  sweep                                    run every Options value and every pair of fields through the reference, forward and reversed, into corpus/sweep.jsonl
  transcripts [case.json ...]              run the functions that read transcripts over each made-up case with the reference and the Go port, write the reference's answers into corpus/transcripts, and compare
  fixture family/name ...                  record the pinned CLI's answers to control requests the reference never sends, ten identical runs
  account-answers                          record the pinned CLI's initialize account, with a made-up claude.ai sign-in and signed out, for the fake claude
  live [--family f] [--cli path] [family/name ...]  run the reference and the Go port on the pinned CLI and compare every live channel; every scenario in force when none is named
  accounts [--out dir] [family/name ...]   run the reference and the Go port on the pinned CLI against Anthropic's API, only in the GitHub job sdk-parity-accounts.yml; every scenario tagged live when none is named
  prove [--out dir] [family]               run the port's tests and the live tier, and report each family's planned rows; with a family, fail on its planned rows and scenarios not in force
  matrix [--out dir]                       run the nightly matrix: live on the pinned, newest, floor and rotating CLIs, the player fidelity run and the drift report, with no network
  mutate [--out dir]                       kill mutants of the port's contract core with the in-force replay and list its unreached branches, each with its note from corpus/gaps.txt
  floor --probe                            probe paired CLIs downward from the pin and write the oldest that passes to pin.json's floor
  bump <sdk-version> | bump --verify       move the pin to a release and record the corpus at it, then verify the port there; --verify only verifies
  guard                                    print the newest SDK on npm and the version and path of the CLI claude_chat_executable resolves to
  oldest-sdk [--cli path]                  print the oldest SDK the pinned CLI, or the one --cli names, serves; fail when the pin is below it
  port-driver run.json                     drive the Go port through a run as driver.mjs drives the SDK (run by live)
  matrix-run plan.json                     run the matrix's checks with no network (run by matrix)
  loopback-only command [args ...]         bring loopback up in the matrix's network namespace and become the command (run by matrix on Linux)

Linked as "claude", the binary is the tap: it reads tap.json beside the link.
Linked as "fake-mcp", it serves a scenario's stdio MCP server: fake-mcp <name> <server.json>.
Linked as "claude-sweep", it is the CLI the sweep's SDK starts: it reads sweep-cli.json beside the link.`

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
	case "prove":
		err = proveCommand(os.Args[2:])
	case "matrix":
		err = matrixCommand(os.Args[2:])
	case "mutate":
		err = mutateCommand(os.Args[2:])
	case "floor":
		err = floorCommand(os.Args[2:])
	case "bump":
		err = bumpCommand(os.Args[2:])
	case "guard":
		err = guardCommand(os.Args[2:])
	case "oldest-sdk":
		err = oldestSDKCommand(os.Args[2:])
	case portDriverCommand:
		err = portDriver(os.Args[2:])
	case matrixRunCommand:
		err = matrixRun(os.Args[2:])
	case loopbackOnlyCommand:
		err = loopbackOnly(os.Args[2:])
	case "help", "-h", "--help":
		fmt.Println(usage)
		return
	default:
		fail("unknown command " + os.Args[1] + "\n" + usage)
	}
	if err != nil {
		fail(err.Error())
	}
}

func fail(message string) {
	fmt.Fprintln(os.Stderr, message)
	os.Exit(2)
}
