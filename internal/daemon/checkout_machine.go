package daemon

import (
	"context"
	"errors"
	"fmt"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/daemon/internal/checkout"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

func (d *Daemon) resolveCallerHost(source protocol.SessionID, requested *string) (string, error) {
	place := d.here()
	if requested != nil && strings.TrimSpace(*requested) != "" {
		var err error
		if place, err = d.readMachine(*requested); err != nil {
			return "", err
		}
	} else if pid, err := d.store.SessionProfileID(source); err == nil {
		if session := d.profileStore(pid).GetSession(source); session != nil {
			place = d.machineOnWire(session.Host)
		}
	}
	if place.IsLocal() {
		return place.ID(), nil
	}
	row, err := d.machineByID(place.ID())
	if err != nil {
		return "", err
	}
	if _, _, err := d.outpostConn(row.ID); err != nil {
		return "", err
	}
	return row.ID, nil
}

func (d *Daemon) wireHost(id string) *string {
	return d.store.WireHost(id)
}

func canonicalCheckoutPath(path string) (string, error) {
	return filepath.Abs(localMachine().canonicalize(path).path)
}

func (d *Daemon) inspectCheckoutWhole(ctx context.Context, msg protocol.CheckoutInspectMessage) (protocol.CheckoutInspection, error) {
	if cwd, err := canonicalCheckoutPath(msg.Cwd); err == nil && d.checkoutCoord.coveringRestore(cwd) != nil {
		return protocol.CheckoutInspection{Cwd: cwd, Refs: []protocol.CheckoutRef{}, Directories: []protocol.CheckoutDirectory{}}, nil
	}
	return d.inspectCheckout(ctx, msg)
}

func (d *Daemon) inspectCheckout(ctx context.Context, msg protocol.CheckoutInspectMessage) (protocol.CheckoutInspection, error) {
	result := protocol.CheckoutInspection{Refs: []protocol.CheckoutRef{}, Directories: []protocol.CheckoutDirectory{}}
	var err error
	result.Cwd, err = canonicalCheckoutPath(msg.Cwd)
	if err != nil {
		return result, err
	}
	local := checkout.Local(result.Cwd)
	if err := local.Err(); err != nil {
		return result, err
	}
	result.Exists, result.IsDirectory = local.Inspection().Exists, local.Inspection().IsDirectory
	if err := d.requireFinishedCheckout(result.Cwd); err != nil {
		return result, err
	}
	if !local.Present() {
		return result, nil
	}
	err = d.gitExecution().Run(ctx, delegationGitTask, func(ctx context.Context, client *git.Client) error {
		root, rootErr := client.GetRepoRoot(ctx, result.Cwd)
		if rootErr != nil {
			return nil
		}
		result.RepoRoot = localMachine().canonicalize(root).path
		result.MainRepo = localMachine().canonicalize(client.ResolveMainRepoPath(ctx, root)).path
		if relative, err := filepath.Rel(result.RepoRoot, result.Cwd); err == nil && relative != "." {
			result.RepositorySubdir = relative
		}
		branch, _ := client.Output(ctx, git.OpMetadata, result.Cwd, "symbolic-ref", "--short", "HEAD")
		result.Branch = strings.TrimSpace(string(branch))
		if id, err := client.OriginIdentity(ctx, result.MainRepo); err == nil && id.Name != "" {
			result.Identity = protocol.Ptr(id.String())
		}
		for _, ref := range msg.Refs {
			commit, _ := client.Output(ctx, git.OpMetadata, result.MainRepo, "rev-parse", "--verify", ref+"^{commit}")
			resolved := protocol.CheckoutRef{Ref: ref, Commit: strings.TrimSpace(string(commit))}
			if full, _ := client.Output(ctx, git.OpMetadata, result.MainRepo, "rev-parse", "--symbolic-full-name", ref); strings.HasPrefix(strings.TrimSpace(string(full)), "refs/remotes/") {
				resolved.Remote = protocol.Ptr(true)
			}
			result.Refs = append(result.Refs, resolved)
		}
		for _, directory := range msg.Directories {
			root, _ := client.GetRepoRoot(ctx, directory)
			result.Directories = append(result.Directories, protocol.CheckoutDirectory{Path: directory, RepoRoot: localMachine().canonicalize(root).path})
		}
		return nil
	})
	if err != nil {
		return result, err
	}
	path := strings.TrimSpace(protocol.Deref(msg.WorktreePath))
	if path == "" && result.MainRepo != "" && protocol.Deref(msg.WorktreeBranch) != "" {
		path = git.GenerateWorktreePath(result.MainRepo, protocol.Deref(msg.WorktreeBranch))
	}
	if path != "" {
		result.WorktreePath, err = canonicalCheckoutPath(path)
	}
	return result, err
}

// Outpost checkout_inspect round trips took 35-89ms in the bridge receipts.
const remoteCheckoutInspectTripwire = 10 * time.Second

const remoteCheckoutInspectTimer stepclock.Name = "remote-checkout-inspect"

func (d *Daemon) inspectRemoteCheckout(ctx context.Context, host, cwd string) (protocol.CheckoutInspection, error) {
	return d.routeCheckoutInspect(ctx, protocol.CheckoutInspectMessage{Cmd: protocol.CmdCheckoutInspect, Host: host, Cwd: cwd})
}

func (d *Daemon) routeCheckoutInspect(ctx context.Context, msg protocol.CheckoutInspectMessage) (protocol.CheckoutInspection, error) {
	expired := fmt.Errorf("%s did not answer checkout_inspect for %s within %s", msg.Host, msg.Cwd, remoteCheckoutInspectTripwire)
	ctx, cancel := context.WithCancelCause(ctx)
	defer cancel(nil)
	deadline := d.clock.AfterFunc(remoteCheckoutInspectTimer, remoteCheckoutInspectTripwire, func() { cancel(expired) })
	defer deadline.Stop()
	inspection, err := Call[protocol.CheckoutInspection](ctx, d.router(), msg)
	if err != nil && errors.Is(context.Cause(ctx), expired) {
		return inspection, expired
	}
	return inspection, err
}

func (d *Daemon) presentCheckout(ctx context.Context, msg protocol.CheckoutInspectMessage) (protocol.CheckoutInspection, error) {
	if msg.Host != "" {
		return d.routeCheckoutInspect(ctx, msg)
	}
	cwd, err := canonicalCheckoutPath(msg.Cwd)
	if err != nil {
		return protocol.CheckoutInspection{Cwd: msg.Cwd}, err
	}
	if err := d.checkoutCoord.awaitRestore(ctx, d.sharedCheckoutKey(ctx, cwd)); err != nil {
		return protocol.CheckoutInspection{Cwd: cwd}, err
	}
	local := checkout.Local(cwd)
	if err := d.requireFinishedCheckout(cwd); err != nil {
		return local.Inspection(), err
	}
	return local.Inspection(), local.Err()
}

func (d *Daemon) checkouts() *checkout.Resolver {
	return checkout.NewResolver(d.routeCheckoutInspect, d.presentCheckout)
}

func checkoutTarget(host, cwd string, requested *protocol.DelegateCheckout) checkout.Target {
	target := checkout.Target{Machine: host, Cwd: cwd}
	if requested != nil {
		target.WorktreeBranch, target.WorktreePath = &requested.Branch, requested.Path
		target.Refs = []string{"refs/heads/" + requested.Branch}
		if base := protocol.Deref(requested.From); base != "" {
			target.Refs = append(target.Refs, base)
		}
	}
	return target
}

func (d *Daemon) requireCheckout(host, cwd string, requested *protocol.DelegateCheckout) (protocol.CheckoutInspection, error) {
	return d.checkouts().Inspect(context.Background(), checkoutTarget(host, cwd, requested)).Require()
}

func checkoutCommit(inspection protocol.CheckoutInspection, ref string) string {
	for _, resolved := range inspection.Refs {
		if resolved.Ref == ref {
			return resolved.Commit
		}
	}
	return ""
}

func (d *Daemon) delegationExecution(session protocol.SessionID, host, agent string, inspection protocol.CheckoutInspection) garden.Execution {
	return garden.Execution{SessionID: session, Machine: protocol.Ptr(host), Agent: agent, Cwd: inspection.Cwd, Branch: inspection.Branch,
		RepositoryRoot: inspection.MainRepo, RepositorySubdir: inspection.RepositorySubdir, CapturedAt: formatGardenTime(d.gardenTime())}
}

func (d *Daemon) admitStart(ctx context.Context, subject protocol.SessionID, target checkout.Target) (checkout.Admission, error) {
	target.Machine = d.admissionMachine(&target.Machine)
	return d.checkouts().Admit(ctx, string(subject), target)
}

func (d *Daemon) admitPresent(ctx context.Context, subject protocol.SessionID, host *string, cwd string) (checkout.Admission, error) {
	return d.checkouts().AdmitPresent(ctx, string(subject), d.admissionMachine(host), cwd)
}

func (d *Daemon) admissionMachine(host *string) string {
	return protocol.Deref(d.wireHost(protocol.Deref(host)))
}

func (d *Daemon) admittedDirectory(admission checkout.Admission, subject protocol.SessionID, host *string) (string, error) {
	return admission.Directory(string(subject), d.admissionMachine(host))
}
