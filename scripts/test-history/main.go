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

  changed [--main <ref>] [--head <ref>]
      Print each Go test and attn-testworld wire test that <ref>..HEAD
      changes, one unit per line. Asks no service.

  explain --test '<unit>' [--json]
      Show a unit's last failure and passes in each lane, its cost and its
      rerun command.

explain asks the history service, which holds every machine's receipts and
follows GitHub's main: a test failed on main when a clean receipt of a main
commit, started within 14 days before main's head, records it failing.

The service is $ATTN_TEST_HISTORY_URL, or the default history service; its
token is in ${XDG_CONFIG_HOME:-~/.config}/attn-test-history/token.
The spool is $ATTN_TEST_HISTORY_DIR, or attn-test-history in the Git common directory. On the
development machines runlog (shell-config) uploads what is sealed there within a minute.
`

func main() {
	if len(os.Args) < 2 {
		fmt.Fprint(os.Stderr, usage)
		os.Exit(2)
	}
	switch os.Args[1] {
	case "capture":
		os.Exit(capture(os.Args[2:]))
	case "recover":
		os.Exit(recoverWorking())
	case "summary":
		os.Exit(summary(os.Args[2:]))
	case "changed":
		os.Exit(changedCommand(os.Args[2:]))
	case "explain":
		os.Exit(explainCommand(os.Args[2:]))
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
