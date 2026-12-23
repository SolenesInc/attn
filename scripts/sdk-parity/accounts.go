package main

import (
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"time"

	"github.com/victorarias/attn/internal/launchenv"
	"github.com/victorarias/attn/internal/sdkparity"
)

// accountsTokenTripwire caps one run's input, output and cache-write tokens. The second accounts run (CLI 2.1.353,
// 2026-12-19), on a subscription with its feature flags on and cold caches, spent 318,236 tokens over 20 runs, the
// largest 55,859 (background/subagent-reply); the first, with them off, 145,242 over 17, the largest 18,243.
const accountsTokenTripwire = 250_000

// accountsKeyVariable names the variable that holds the API key the accounts command spends from. A shell's own
// ANTHROPIC_API_KEY never starts a paid run.
const accountsKeyVariable = "SDK_PARITY_ANTHROPIC_API_KEY"

// accountsCommand runs every scenario tagged live, or those named, with the reference and with the port on the
// pinned CLI against Anthropic's API with an API key (D19), and compares argv, env, stdin and the kinds of the
// yielded messages. It writes each run's recording and accounts.txt under --out.
func accountsCommand(args []string) error {
	flags := flag.NewFlagSet("accounts", flag.ContinueOnError)
	out := flags.String("out", "", "write accounts.txt and the recordings under this folder")
	if err := flags.Parse(args); err != nil {
		return err
	}
	key := os.Getenv(accountsKeyVariable)
	if key == "" {
		return fmt.Errorf("accounts needs an Anthropic API key in %s", accountsKeyVariable)
	}
	p, err := readPin()
	if err != nil {
		return err
	}
	f, versionDir, err := requireFetched(p)
	if err != nil {
		return err
	}
	names := flags.Args()
	if len(names) == 0 {
		if names, err = liveScenarios(); err != nil {
			return err
		}
	}
	if len(names) == 0 {
		return errors.New("no scenario is tagged live")
	}
	batch := filepath.Join(runsDir(), "accounts-"+time.Now().Format("20060102-150405"))
	if *out == "" {
		*out = filepath.Join(batch, "report")
	}
	if err := os.MkdirAll(*out, 0o755); err != nil {
		return err
	}
	report, err := os.Create(filepath.Join(*out, "accounts.txt"))
	if err != nil {
		return err
	}
	defer report.Close()
	w := io.MultiWriter(os.Stdout, report)
	run := accountsRun{f: f, versionDir: versionDir, batch: batch, out: *out, spec: accountsSpec{apiKey: key, tokenTripwire: accountsTokenTripwire}}
	fmt.Fprintf(w, "accounts: SDK %s on CLI %s with an API key; token tripwire %d per run\n", f.SDK, f.CLI, accountsTokenTripwire)
	failed, total, largest := 0, 0, 0
	for _, name := range names {
		reference, err := run.side(w, name, "reference")
		total += reference.tokens
		largest = max(largest, reference.tokens)
		if err != nil {
			if errors.As(err, new(interrupted)) || errors.As(err, new(notAPIKey)) {
				return err
			}
			fmt.Fprintf(w, "%s: FAILED: %v\n", name, err)
			failed++
			continue
		}
		port, err := run.side(w, name, "port")
		total += port.tokens
		largest = max(largest, port.tokens)
		if err != nil {
			if errors.As(err, new(interrupted)) || errors.As(err, new(notAPIKey)) {
				return err
			}
			fmt.Fprintf(w, "%s: FAILED: %v\n", name, err)
			failed++
			continue
		}
		diffs := sdkparity.Diff(name, sdkparity.Normalize(reference.recording), sdkparity.Normalize(port.recording), sdkparity.Accounts, sdkparity.Deviations())
		if len(diffs) == 0 {
			fmt.Fprintf(w, "%s: the port matches the reference on every accounts channel\n", name)
			continue
		}
		failed++
		for _, d := range diffs {
			fmt.Fprintf(w, "%s: %s\n", name, d)
		}
		fmt.Fprintf(w, "%s: the port differs from the reference on %d channels\n", name, len(diffs))
		paired, err := run.side(w, name, "reference-paired")
		total += paired.tokens
		largest = max(largest, paired.tokens)
		switch {
		case errors.As(err, new(interrupted)) || errors.As(err, new(notAPIKey)):
			return err
		case err != nil:
			fmt.Fprintf(w, "%s: paired reference run failed: %v\n", name, err)
		default:
			again := sdkparity.Diff(name, sdkparity.Normalize(reference.recording), sdkparity.Normalize(paired.recording), sdkparity.Accounts, sdkparity.Deviations())
			if len(again) == 0 {
				fmt.Fprintf(w, "%s: paired reference run reproduces the first: the port differs, or the CLI or the model varies too rarely for one pair to show\n", name)
			} else {
				fmt.Fprintf(w, "%s: paired reference run differs from the first on %d channels, so the CLI or the model varies here:\n%s\n", name, len(again), again[0])
			}
		}
	}
	fmt.Fprintf(w, "accounts: %d tokens in all; the largest run took %d, against a tripwire of %d per run\n", total, largest, accountsTokenTripwire)
	if failed > 0 {
		return fmt.Errorf("accounts: %d of %d scenarios failed; the report is in %s", failed, len(names), *out)
	}
	fmt.Fprintf(w, "accounts: %d of %d scenarios match\n", len(names), len(names))
	return nil
}

type accountsRun struct {
	f          fetched
	versionDir string
	batch      string
	out        string
	spec       accountsSpec
}

// side runs one scenario once with the reference or the port, prints its tokens and writes its recording.
func (a accountsRun) side(w io.Writer, name, side string) (runResult, error) {
	sc, path, err := loadScenario(name)
	if err != nil {
		return runResult{}, err
	}
	if sc.CLI != nil {
		return runResult{}, fmt.Errorf("%s runs the scripted CLI; the accounts tier runs only the real one", name)
	}
	dir, ok := equalLengthDirs[side]
	if !ok {
		dir = side
	}
	spec := a.spec
	result, err := runReference(runSpec{
		scenario: sc, scenarioPath: path, fetched: a.f, versionDir: a.versionDir,
		root: filepath.Join(a.batch, filepath.FromSlash(sc.Name), dir), tripwire: firstRecordingTripwire,
		port: side == "port", accounts: &spec,
	})
	fmt.Fprintf(w, "%s: %s: %d tokens\n", name, side, result.tokens)
	if err != nil {
		return result, fmt.Errorf("%s: %w", side, err)
	}
	if bad := sdkparity.CheckYielded(result.recording); len(bad) > 0 {
		return result, fmt.Errorf("the %s yielded what its stdout does not hold: %s", side, bad[0])
	}
	return result, result.recording.Write(filepath.Join(a.out, filepath.FromSlash(sc.Name), side))
}

// notAPIKey stops the whole command: a CLI that signed in with anything but the API key would do so again.
type notAPIKey struct{ reason string }

func (n notAPIKey) Error() string {
	return "stopped before the first prompt: " + n.reason
}

// accountsOutcome reads what the tap recorded for each CLI process of a run: the run's tokens, and whether a process
// was refused or stopped past the tripwire.
func accountsOutcome(tapDir string, tripwire int) (int, error) {
	tokens := 0
	for _, a := range runAccounts(tapDir) {
		tokens += a.Tokens
		if a.Refused != "" {
			return tokens, notAPIKey{reason: a.Refused}
		}
		if a.Tripped {
			return tokens, fmt.Errorf("the run passed its token tripwire of %d and was stopped", tripwire)
		}
	}
	return tokens, nil
}

// accountsEnv is the base environment with the API key in place of the fake API's, and without the fake API's URL, the
// refusing proxy and the switch that turns remote feature flags off, so the CLI reaches Anthropic as a user's does. DISABLE_AUTOUPDATER stays, so a run never replaces
// the pinned CLI.
func accountsEnv(base []string, key string) []string {
	env := launchenv.Without(base, "ANTHROPIC_BASE_URL", "ANTHROPIC_API_KEY", "HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy", "NO_PROXY", "no_proxy", "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC")
	return append(env, "ANTHROPIC_API_KEY="+key)
}

// liveScenarios names every scenario tagged live.
func liveScenarios() ([]string, error) {
	names, err := allScenarios()
	if err != nil {
		return nil, err
	}
	var live []string
	for _, name := range names {
		sc, _, err := loadScenario(name)
		if err != nil {
			return nil, err
		}
		if sc.Has(sdkparity.TagLive) {
			live = append(live, name)
		}
	}
	slices.Sort(live)
	return live, nil
}
