package daemon

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"strings"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

// The deepest clone on the Mac and on ai-sandbox sits 4 levels under ~/projects, and depth 4 reads 320 and 894
// folders there (plot s-99kvcf F4); depth 2 misses 7 of the Mac's 73 clones.
const projectsScanDepth = 4

func (d *Daemon) scanRepositoriesHere(_ context.Context, msg protocol.RepositoryScanMessage) (protocol.RepositoryScan, error) {
	projects := git.ExpandPath(d.setting(setting.ProjectsDirectory))
	roots := []git.ScanRoot{{Path: projects, Depth: projectsScanDepth}}
	for _, path := range msg.Paths {
		roots = append(roots, git.ScanRoot{Path: git.ExpandPath(path)})
	}
	scan := protocol.RepositoryScan{ProjectsDirectory: projects, Checkouts: []protocol.RepositoryCheckout{}}
	for _, checkout := range d.repositoryIndex.Scan(roots) {
		scan.Checkouts = append(scan.Checkouts, protocol.RepositoryCheckout{
			Path: checkout.Path, MainRepo: nonEmptyText(checkout.MainRepo), Origin: checkout.Origin, OtherRemotes: checkout.OtherRemotes, Branch: checkout.Branch,
		})
	}
	return scan, nil
}

func (d *Daemon) cloneRepositoryHere(ctx context.Context, msg protocol.RepositoryCloneMessage) (protocol.RepositoryCloneResult, error) {
	path := git.ExpandPath(msg.Path)
	if !holdsCloneOf(path, msg.Identity) {
		if err := landingFolderFree(path); err != nil {
			return protocol.RepositoryCloneResult{}, err
		}
		pausepoint.At(pausepoint.RepositoryCloneStarting)
		err := d.gitExecution().Run(ctx, delegationGitTask, func(ctx context.Context, client *git.Client) error {
			_, err := client.ClonePersonal(ctx, msg.URL, path, msg.Identity)
			return err
		})
		if err != nil && !holdsCloneOf(path, msg.Identity) {
			return protocol.RepositoryCloneResult{}, fmt.Errorf("%s; %s", cloneFailure(err.Error()), forgeSignIn(ctx, msg.URL))
		}
	}
	cloned, err := gitValue(ctx, d.gitExecution(), delegationGitTask, func(ctx context.Context, client *git.Client) (string, error) {
		return client.ValidateLocalClone(ctx, path, msg.Identity)
	})
	if err != nil {
		return protocol.RepositoryCloneResult{}, err
	}
	return protocol.RepositoryCloneResult{Path: cloned}, nil
}

func holdsCloneOf(path, identity string) bool {
	held, ok := git.ParseRemote(git.ReadOriginURL(path))
	return ok && held.String() == identity
}

func landingFolderFree(path string) error {
	entries, err := os.ReadDir(path)
	switch {
	case errors.Is(err, os.ErrNotExist):
		return nil
	case err != nil:
		return fmt.Errorf("%s is taken: %w; nothing was cloned", path, err)
	case len(entries) == 0:
		return os.Remove(path)
	}
	if origin := git.ReadOriginURL(path); origin != "" {
		return fmt.Errorf("%s is taken: it holds a clone of %s; nothing was cloned", path, origin)
	}
	names := make([]string, 0, 3)
	for _, entry := range entries[:min(3, len(entries))] {
		names = append(names, entry.Name())
	}
	if len(entries) == 1 {
		return fmt.Errorf("%s is taken: it holds %s; nothing was cloned", path, names[0])
	}
	return fmt.Errorf("%s is taken: it holds %d entries, such as %s; nothing was cloned", path, len(entries), strings.Join(names, ", "))
}

func cloneFailure(output string) string {
	for _, line := range strings.Split(output, "\n") {
		if cause, ok := strings.CutPrefix(strings.TrimSpace(line), "fatal: "); ok {
			return cause
		}
	}
	return lastLine(output)
}

func lastLine(text string) string {
	lines := strings.Split(strings.TrimSpace(text), "\n")
	return strings.TrimSpace(lines[len(lines)-1])
}

func forgeSignIn(ctx context.Context, cloneURL string) string {
	identity, _ := git.ParseRemote(cloneURL)
	forge := identity.Host
	facts := []string{}
	if _, err := exec.LookPath("gh"); err == nil {
		if exec.CommandContext(ctx, "gh", "auth", "status", "--hostname", forge).Run() == nil {
			facts = append(facts, "gh is signed in")
		} else {
			facts = append(facts, "gh is not signed in")
		}
	}
	if strings.HasPrefix(cloneURL, "https://") {
		if gitHasCredential(ctx, forge) {
			facts = append(facts, "git has a credential for https://"+forge)
		} else {
			facts = append(facts, "git has no credential for https://"+forge)
		}
	} else {
		facts = append(facts, sshSignIn(ctx, cloneURL, forge))
	}
	return forge + " sign-in on this machine: " + strings.Join(facts, " · ")
}

func gitHasCredential(ctx context.Context, forge string) bool {
	fill := exec.CommandContext(ctx, "git", "credential", "fill")
	fill.Stdin = strings.NewReader("protocol=https\nhost=" + forge + "\n\n")
	fill.Env = append(os.Environ(), "GIT_TERMINAL_PROMPT=0", "GIT_ASKPASS=", "SSH_ASKPASS=")
	out, err := fill.Output()
	return err == nil && strings.Contains(string(out), "password=")
}

func sshSignIn(ctx context.Context, cloneURL, forge string) string {
	user := "git"
	if scheme, rest, ok := strings.Cut(cloneURL, "://"); ok && scheme == "ssh" {
		cloneURL = rest
	}
	if at := strings.Index(cloneURL, "@"); at > 0 {
		user = cloneURL[:at]
	}
	out, _ := exec.CommandContext(ctx, "ssh", "-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10", user+"@"+forge).CombinedOutput()
	reply := lastLine(string(out))
	if reply == "" {
		return "ssh to " + user + "@" + forge + " answered nothing"
	}
	return "ssh to " + user + "@" + forge + ": " + reply
}
