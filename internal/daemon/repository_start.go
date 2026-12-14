package daemon

import (
	"cmp"
	"context"
	"errors"
	"fmt"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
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
	picked, err := d.routeRepository(ctx, arg.Identity, d.agentOffer(msg), d.launcherPool(), d.here().ID())
	if err != nil {
		return refused(err)
	}
	picked.reservation.release()
	msg.Host = d.wireHost(picked.host)
	return &picked.found, nil
}

// agentOffer says whether the machine at host can start msg's agent, as the launch's harness step will find; nil for a
// terminal, which every machine starts, and for no agent, which the spawn refuses itself.
func (d *Daemon) agentOffer(msg *protocol.SpawnSessionMessage) func(ctx context.Context, host string) error {
	agent := harnessID(msg.Agent)
	if agent == protocol.AgentShellValue || agent == "" {
		return nil
	}
	explicit := strings.TrimSpace(protocol.Deref(msg.Executable))
	driver, hasDriver := d.ensurePluginRegistry().driver(agent)
	if hasDriver {
		agent = driver.Agent
	}
	return func(ctx context.Context, host string) error {
		wire := protocol.Deref(d.wireHost(host))
		if hasDriver && wire == "" {
			return nil
		}
		return d.requireCatalogAgent(ctx, wire, agent, cmp.Or(protocol.Deref(msg.Kind), harness.Terminal), explicit, true)
	}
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
		if err := d.resolveLaunchCwd(req, placement.Path); err != nil || req.msg.Worktree == nil {
			return err
		}
		return d.readWorktreeRepository(ctx, req)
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
			if err := d.store.SetLaunchStep(req.msg.ID, i, *step, busFact(FactSessionLaunchChanged, string(req.msg.ID))); err != nil {
				d.logf("launch %s: record step %s: %v", req.msg.ID, step.Kind, err)
			} else {
				d.announceCommitted()
			}
		}
		return
	}
}

func sentence(text string) string {
	first, size := utf8.DecodeRuneInString(text)
	return string(unicode.ToUpper(first)) + text[size:]
}
