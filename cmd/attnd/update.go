package main

import (
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/selfupdate"
)

const updateUsage = `usage: attn update status [--json]
       attn update request [--reason <text>] [--profile <name|id>]
       attn update start --staged <dir> [--without <outpost>]...
       attn update stage-fleet --build <json> --from-machine <id> --from-name <name> [--without <outpost>]...

status shows how attn was installed, the current build, what is available, and
the current update run. On an outpost, the home answers.

start installs the staged tree in <dir>, a checkout after make build-app, the
way the app's Update does: it stages every outpost but those named with
--without, then restarts attn on the new build and switches the outposts. On a
machine that dials its home, it stages the home and the home's outposts
instead, switches the home's binaries, and then restarts attn here; the home
restarts on the build at this machine's next dial and switches its outposts.
make install runs it. It prints the run's rows as they change, and exits 0
when the run is done, 1 when it failed, and 3 when this attn runs no such
update: self_update_enabled is off, no daemon answers, the daemon is an older
build, the staged daemon is the build it already runs (only the app changed),
or this is a release install. Then nothing changed, and make install installs
the tree itself.

stage-fleet is what start runs at the home over ssh on a machine that dials
its home: the home stages the build on its outposts and switches them once it
restarts on that build. It prints JSON: the home's run, or the outpost
platforms whose binaries the home lacks, which the machine sends before it
asks again.

request asks the user to update attn. The user decides in the app; the asking
session gets an inbox notice when the update finishes. The request belongs to
the session's profile; outside a session with more than one profile, name one
with --profile.`

func runUpdate() {
	if len(os.Args) >= 3 && os.Args[2] == "request" {
		runUpdateRequest()
		return
	}
	if len(os.Args) >= 3 && os.Args[2] == "start" {
		runUpdateStart()
		return
	}
	if len(os.Args) >= 3 && os.Args[2] == "stage-fleet" {
		runUpdateStageFleet()
		return
	}
	if len(os.Args) < 3 || os.Args[2] != "status" {
		fmt.Fprintln(os.Stderr, updateUsage)
		os.Exit(2)
	}
	flags := flag.NewFlagSet("update status", flag.ContinueOnError)
	flags.SetOutput(io.Discard)
	asJSON := flags.Bool("json", false, "")
	if err := flags.Parse(os.Args[3:]); err != nil || flags.NArg() != 0 {
		fmt.Fprintln(os.Stderr, updateUsage)
		os.Exit(2)
	}
	status, err := client.New("").UpdateStatus()
	if err != nil {
		fmt.Fprintf(os.Stderr, "attn update status: %v\n", err)
		os.Exit(1)
	}
	if *asJSON {
		encoder := json.NewEncoder(os.Stdout)
		encoder.SetIndent("", "  ")
		_ = encoder.Encode(status)
		return
	}
	fprintUpdateStatus(os.Stdout, *status)
}

func fprintUpdateStatus(w io.Writer, status protocol.UpdateStatus) {
	if outpost := protocol.Deref(status.Outpost); outpost != "" {
		fmt.Fprintf(w, "Install:    outpost %s; its home is a %s install\n", outpost, selfupdate.Kind(protocol.Deref(status.HomeKind)).Label())
	} else {
		fmt.Fprintf(w, "Install:    %s\n", selfupdate.Kind(status.Kind).Label())
	}
	fmt.Fprintf(w, "Build:      %s, commit %s\n", status.Version, status.Commit)
	fmt.Fprintf(w, "Available:  %s\n", updateAvailability(status))
	fmt.Fprintf(w, "Update run: %s\n", updateRunSummary(status.Run))
	if status.Run != nil {
		for _, row := range status.Run.Outposts {
			fmt.Fprintln(w, "  "+updateRowLine(row))
		}
	}
	if refusal := protocol.Deref(status.Refusal); refusal != "" {
		fmt.Fprintln(w, refusal)
	}
}

func updateRunSummary(run *protocol.UpdateRun) string {
	if run == nil {
		return "none"
	}
	if outcome := protocol.Deref(run.Outcome); outcome != "" {
		return string(run.Phase) + ": " + outcome
	}
	return string(run.Phase) + ", log at " + run.LogPath
}

// updateRowLine is one machine of a run: its role, name and state, then the build it runs, and for a failure
// the reason, its cause and the one action.
func updateRowLine(row protocol.UpdateOutpostProgress) string {
	role := "outpost"
	switch protocol.Deref(row.Role) {
	case protocol.UpdateMachineRoleHome:
		role = "home"
	case protocol.UpdateMachineRoleAppMachine:
		role = "app machine"
	}
	line := fmt.Sprintf("%-11s %s: %s", role, row.Name, row.State)
	if reason := protocol.Deref(row.Reason); reason != "" {
		line += " (" + strings.ReplaceAll(string(reason), "_", " ") + ")"
	}
	if detail := protocol.Deref(row.Detail); detail != "" {
		line += ": " + detail
	}
	if build := protocol.Deref(row.Build); build != "" {
		line += "; build " + build
	}
	if action := protocol.Deref(row.Action); action != "" {
		line += "; " + action
	}
	return line
}

const (
	noStagedUpdateExit = 3
	// A status read is one socket round trip, and a row changes every few seconds at most.
	updateFollowInterval = 250 * time.Millisecond
)

func runUpdateStart() {
	flags := flag.NewFlagSet("update start", flag.ContinueOnError)
	flags.SetOutput(io.Discard)
	staged := flags.String("staged", "", "")
	var without stringSliceFlag
	flags.Var(&without, "without", "")
	if err := flags.Parse(os.Args[3:]); err != nil || flags.NArg() != 0 || *staged == "" {
		fmt.Fprintln(os.Stderr, updateUsage)
		os.Exit(2)
	}
	dir, err := filepath.Abs(*staged)
	if err != nil {
		fmt.Fprintf(os.Stderr, "attn update start: %v\n", err)
		os.Exit(2)
	}
	c := client.New("")
	run, err := c.StartStagedUpdate(dir, without)
	if err != nil {
		fmt.Fprintf(os.Stderr, "attn update start: attn here runs no staged update: %v\n", err)
		os.Exit(noStagedUpdateExit)
	}
	os.Exit(followUpdateRun(c, *run, os.Stdout))
}

// followUpdateRun prints the run's phase and rows as they change, across the
// daemon's restart, and returns the exit code of how the run ended.
func followUpdateRun(c *client.Client, run protocol.UpdateRun, w io.Writer) int {
	shown := map[string]string{}
	show := func(key, line string) {
		if shown[key] != line {
			shown[key] = line
			fmt.Fprintln(w, line)
		}
	}
	unansweredLimit := selfupdate.StepTimeoutFromEnv()
	var unansweredSince time.Time
	for {
		show("", "Update run: "+string(run.Phase))
		for _, row := range run.Outposts {
			show(row.ID, "  "+updateRowLine(row))
		}
		switch run.Phase {
		case protocol.UpdatePhaseDone:
			fmt.Fprintln(w, protocol.Deref(run.Outcome))
			return 0
		case protocol.UpdatePhaseFailed:
			fmt.Fprintln(w, protocol.Deref(run.Outcome))
			return 1
		}
		time.Sleep(updateFollowInterval)
		status, err := c.UpdateStatusOf(run.ID)
		if err != nil {
			if unansweredSince.IsZero() {
				unansweredSince = time.Now()
			}
			if time.Since(unansweredSince) > unansweredLimit {
				fmt.Fprintf(w, "attn has not answered for %s (%s): %v. The run's log is %s\n", unansweredLimit, selfupdate.StepTimeoutEnv, err, run.LogPath)
				return 1
			}
			continue
		}
		unansweredSince = time.Time{}
		if status.Run == nil || status.Run.ID != run.ID {
			fmt.Fprintf(w, "attn no longer shows this update run; its log is %s\n", run.LogPath)
			return 1
		}
		run = *status.Run
	}
}

func runUpdateStageFleet() {
	flags := flag.NewFlagSet("update stage-fleet", flag.ContinueOnError)
	flags.SetOutput(io.Discard)
	build := flags.String("build", "", "")
	fromMachine := flags.String("from-machine", "", "")
	fromName := flags.String("from-name", "", "")
	var without stringSliceFlag
	flags.Var(&without, "without", "")
	if err := flags.Parse(os.Args[3:]); err != nil || flags.NArg() != 0 || *build == "" || *fromMachine == "" || *fromName == "" {
		fmt.Fprintln(os.Stderr, updateUsage)
		os.Exit(2)
	}
	result, err := client.New("").StageFleet(protocol.StageFleetMessage{Build: *build, FromMachine: *fromMachine, FromName: *fromName, WithoutOutposts: without})
	if err != nil {
		fmt.Fprintf(os.Stderr, "attn update stage-fleet: %v\n", err)
		os.Exit(1)
	}
	_ = json.NewEncoder(os.Stdout).Encode(result)
}

func runUpdateRequest() {
	flags := flag.NewFlagSet("update request", flag.ContinueOnError)
	flags.SetOutput(io.Discard)
	reason := flags.String("reason", "", "")
	profile := flags.String("profile", "", "")
	if err := flags.Parse(os.Args[3:]); err != nil || flags.NArg() != 0 {
		fmt.Fprintln(os.Stderr, updateUsage)
		os.Exit(2)
	}
	c := client.New("")
	caller, err := currentSession(c)
	if err != nil {
		fmt.Fprintf(os.Stderr, "attn update request: %v\n", err)
		os.Exit(1)
	}
	result, err := c.RequestUpdate(caller, *profile, *reason)
	if err != nil {
		fmt.Fprintf(os.Stderr, "attn update request: %v\n", err)
		os.Exit(1)
	}
	if result.JoinedRun != nil {
		fmt.Printf("An update is already running (phase %s). You will get an inbox notice when it finishes.\n", result.JoinedRun.Phase)
		return
	}
	fmt.Println("Asked the user to update attn. You will get an inbox notice when it finishes, or if the user declines.")
}

func updateAvailability(status protocol.UpdateStatus) string {
	if version := protocol.Deref(status.AvailableVersion); version != "" {
		return version + " " + protocol.Deref(status.AvailableURL)
	}
	if checkError := protocol.Deref(status.CheckError); checkError != "" {
		return "unknown, the last check failed: " + checkError
	}
	if checkedAt := protocol.Deref(status.CheckedAt); checkedAt != "" {
		return "up to date, checked " + checkedAt
	}
	return "not checked"
}
