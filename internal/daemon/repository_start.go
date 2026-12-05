package daemon

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
)

// routeRepositoryStart reads a start that names a repository (D24). A new start with no machine goes where
// routeRepository picks, before the session is stored, and its launch's repository step finds or clones the clone
// there. A resumed launch keeps the machine its first run took.
func (d *Daemon) routeRepositoryStart(ctx context.Context, msg *protocol.SpawnSessionMessage, policy internalSpawnPolicy) (*foundRepository, *spawnRejection) {
	text := strings.TrimSpace(protocol.Deref(msg.Repository))
	if text == "" {
		return nil, nil
	}
	refused := func(err error) (*foundRepository, *spawnRejection) { return nil, &spawnRejection{err: err} }
	if err := d.requireRepositoryResolver(); err != nil {
		return refused(err)
	}
	switch {
	case msg.Cwd != "":
		return refused(errors.New("a start names a repository or a cwd, not both"))
	case msg.Worktree != nil:
		return refused(errors.New("a start that names a repository takes no worktree; start in a clone's folder for one"))
	case !policy.resumesLaunch && d.store.Get(msg.ID) != nil:
		return refused(fmt.Errorf("session %s already exists; a repository starts only a new session", msg.ID))
	}
	arg, err := git.ParseRepoArg(text)
	if err != nil {
		return refused(err)
	}
	if arg.Short != nil {
		return refused(fmt.Errorf("name the repository in full, as host/owner/name, not %s", text))
	}
	found := foundRepository{Identity: arg.Identity, Scans: map[string]protocol.RepositoryScan{}}
	if policy.resumesLaunch || strings.TrimSpace(protocol.Deref(msg.Host)) != "" {
		return &found, nil
	}
	host, found, err := d.routeRepository(ctx, arg.Identity)
	if err != nil {
		return refused(err)
	}
	msg.Host = d.wireHost(host)
	return &found, nil
}

// repositoryLaunchStep finds the repository's clone on the session's machine, or clones it there, and starts the
// session in it (D16, D22).
func (d *Daemon) repositoryLaunchStep(req *spawnRequest) launchStep {
	found := *req.repository
	host := d.machineOnWire(req.msg.Host).ID()
	step := launchStep{LaunchStep: protocol.LaunchStep{Kind: protocol.LaunchStepKindRepository, Label: "Find " + found.Identity.Name + " on " + d.repositoryMachineName(host)}}
	step.run = func(ctx context.Context) error {
		placement, err := d.placeRepository(ctx, found, host, repositoryWant{}, func(progress string) { d.relabelLaunchStep(req, protocol.LaunchStepKindRepository, sentence(progress)) })
		if err != nil {
			return err
		}
		return d.resolveLaunchCwd(req, placement.Path)
	}
	return step
}

func (d *Daemon) relabelLaunchStep(req *spawnRequest, kind protocol.LaunchStepKind, label string) {
	for i := range req.launch.steps {
		step := &req.launch.steps[i].LaunchStep
		if step.Kind != kind {
			continue
		}
		step.Label = label
		if req.launch.recorded {
			if err := d.store.SetLaunchStep(req.msg.ID, i, *step); err != nil {
				d.logf("launch %s: record step %s: %v", req.msg.ID, step.Kind, err)
			}
			d.publishFact(FactSessionLaunchChanged, string(req.msg.ID), nil)
		}
		return
	}
}

func sentence(text string) string {
	first, size := utf8.DecodeRuneInString(text)
	return string(unicode.ToUpper(first)) + text[size:]
}
