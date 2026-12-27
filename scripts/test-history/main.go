package main

import (
	"encoding/json"
	"fmt"
	"os"

	"github.com/victorarias/attn/testhistory"
)

const usage = `usage: go tool test-history <command>

  capture <runner> [--unit <unit>]... [--shard <shard>] [--receipt-out <file>] [--side-by-side] -- <command>
      Run a test command and seal a receipt of what it observed into the spool.
      Runners: go, native, cargo. For go, the command is the
      arguments to go test. The exit status is the command's own.
      --unit names a requested unit; one that reports nothing is MISSING.
      --shard labels the receipt; it defaults to the command's --shard.
      --receipt-out also writes the sealed receipt to a file.
      --side-by-side, for cargo, builds the tests, without the examples, and
      then runs their programs beside each other, as many as free memory and
      cores allow. A failed program does not stop the others. Each program's
      output is printed when it ends.
  recover
      Seal the working files of invocations that ended without sealing.
  summary <receipt.json>
      Print one line per requested unit (or reported unit, when none was
      requested); exit 1 unless each passed or skipped.
  sync
      Upload the sealed receipts the history service has not acknowledged,
      then delete this machine's sealed receipts and upload markers last
      modified more than the 14-day window and a day ago. Prints how many
      receipts it uploaded and how many wait to upload, and each warning the
      service sends, such as storage past its daily tripwire. Exits 1 when the
      upload fails or a receipt is refused.
  spool
      Print the spool directory.

  land --units-out <file> --group <group>... [--main <ref>]
      Run sync, then choose the landing tests for HEAD's change against <ref>
      (default origin/main), as scripts/land-gate.sh does, for the groups it
      matched: their baseline units, the tests the change touches, and every
      Go test that failed on main within the window and has since passed
      there, until it passes on 30 later main revisions; one still red on
      main is listed, not run. Writes the units to run, one per line, to
      <file>, and prints each added, red, missing or unavailable test with
      its reason. When the history service does not answer, it chooses the
      baseline and the tests the change touches.
  select [--group <group>]... [--main <ref>] [--json]
      What land would choose for this checkout's change, including the
      failures that have cleared; groups default to those the change matches.
  explain --test '<unit>' [--json]
      Show a unit's last failure and passes in each lane, whether landings
      still run it, its cost and its rerun command.
  report --receipts <dir> [--source <text>] [--dormant-after <n>]
         [--format table|markdown|json] [--main <ref>]
      Rank the tests that failed on clean commits of <ref> (default
      origin/main): a flake also passed, failed cases included, on the commit
      of its last failure; an unresolved failure did not. Passes since counts
      the commits where the test passed after its last failure; from --dormant-after (default 60) on,
      a flake is dormant. Also lists fixed waits: Go tests whose latest CI
      passes all sit out the same 15s or more. Reads every receipt under
      --receipts; scripts/ci-flake-report.sh fills it with CI's artifacts.
      --source describes where the receipts came from in the header.
  replay --from <rev> --receipts <dir> [--main <ref>] [--machine <class>]
      For each main commit after <rev>, print as a JSON line what the baseline
      and the landing rule would have selected from the receipts under <dir>
      that existed when it was committed, and which failures observed on that
      commit each included.

land, select and explain ask the history service, which holds every
machine's receipts and follows GitHub's main: a test failed on main when a
clean receipt of a main commit, started within 14 days before main's head,
records it failing. report and replay apply the same rule to the receipts
under --receipts and the head of --main.

The service is $ATTN_TEST_HISTORY_URL, or the default history service; its
token is in ${XDG_CONFIG_HOME:-~/.config}/attn-test-history/token.
The spool is $ATTN_TEST_HISTORY_DIR, or attn-test-history in the Git common directory.
`

func main() {
	if len(os.Args) < 2 {
		fmt.Fprint(os.Stderr, usage)
		os.Exit(2)
	}
	switch os.Args[1] {
	case "capture":
		os.Exit(capture(os.Args[2:]))
	case noteCargoStart:
		os.Exit(noteStart(os.Args[2:]))
	case "recover":
		os.Exit(recoverWorking())
	case "summary":
		os.Exit(summary(os.Args[2:]))
	case "land":
		os.Exit(landCommand(os.Args[2:]))
	case "select":
		os.Exit(selectCommand(os.Args[2:]))
	case "explain":
		os.Exit(explainCommand(os.Args[2:]))
	case "report":
		os.Exit(reportCommand(os.Args[2:]))
	case "replay":
		os.Exit(replayCommand(os.Args[2:]))
	case "sync":
		os.Exit(syncHistory(os.Args[2:]))
	case "spool":
		dir, err := spoolDir()
		if err != nil {
			fmt.Fprintln(os.Stderr, "test-history:", err)
			os.Exit(1)
		}
		fmt.Println(dir)
	default:
		fmt.Fprint(os.Stderr, usage)
		os.Exit(2)
	}
}

func recoverWorking() int {
	dir, err := spoolDir()
	if err != nil {
		fmt.Fprintln(os.Stderr, "test-history:", err)
		return 1
	}
	recoveries, err := testhistory.Spool{Dir: dir}.Recover()
	if err != nil {
		fmt.Fprintln(os.Stderr, "test-history:", err)
		return 1
	}
	status := 0
	for _, recovery := range recoveries {
		if recovery.Err != nil {
			fmt.Fprintf(os.Stderr, "test-history: %s: %v\n", recovery.InvocationID, recovery.Err)
			status = 1
			continue
		}
		fmt.Printf("%s: %s\n", recovery.InvocationID, recovery.Outcome)
	}
	return status
}

func summary(args []string) int {
	if len(args) != 1 {
		fmt.Fprint(os.Stderr, usage)
		return 2
	}
	data, err := os.ReadFile(args[0])
	if err != nil {
		fmt.Fprintln(os.Stderr, "test-history:", err)
		return 1
	}
	var receipt testhistory.Receipt
	if err := json.Unmarshal(data, &receipt); err != nil {
		fmt.Fprintf(os.Stderr, "test-history: %s: %v\n", args[0], err)
		return 1
	}
	if receipt.Schema != testhistory.Schema {
		fmt.Fprintf(os.Stderr, "test-history: %s has schema %q; this reads %q\n", args[0], receipt.Schema, testhistory.Schema)
		return 1
	}
	status := 0
	for _, line := range testhistory.Summarize(receipt) {
		fmt.Println(line.Text)
		if !line.Settled() {
			status = 1
		}
	}
	return status
}
