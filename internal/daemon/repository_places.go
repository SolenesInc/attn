package daemon

import (
	"cmp"
	"context"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
)

// repositoryPin is the machine id id is pinned to, or empty.
func (d *Daemon) repositoryPin(id git.Identity) (string, error) {
	choices, err := d.store.RepositoryChoices()
	if err != nil {
		return "", err
	}
	for _, choice := range choices {
		if choice.Pinned && choice.Identity == id.String() {
			return choice.Host, nil
		}
	}
	return "", nil
}

// delegationRepository is the repository a delegation's --repo names and the machine it goes to: the caller's
// machine, or the machine the repository is pinned to when the delegation names no machine (D26). A full identity
// follows its own pin. A short owner/name resolves to one identity first, over the caller's machine and the machines
// pinned for identities with that owner and name, and only that identity's pin is followed.
func (d *Daemon) delegationRepository(ctx context.Context, msg *protocol.DelegateMessage, host string) (string, string, bool, error) {
	text := protocol.Deref(msg.Repo)
	arg, err := git.ParseRepoArg(text)
	if err != nil || strings.TrimSpace(protocol.Deref(msg.Host)) != "" {
		found, err := d.identifyRepository(ctx, text, []string{host})
		return found.Identity.String(), host, false, err
	}
	identity := arg.Identity
	if arg.Short != nil {
		hosts, err := d.pinHostsOf(*arg.Short)
		if err != nil {
			return "", "", false, err
		}
		found, err := d.identifyRepository(ctx, text, append([]string{host}, slices.DeleteFunc(hosts, func(h string) bool { return h == host })...))
		if err != nil {
			return "", "", false, err
		}
		identity = found.Identity
	}
	pin, err := d.repositoryPin(identity)
	if err != nil {
		return "", "", false, err
	}
	if pin != "" {
		if host, err = d.resolveCallerHost(protocol.Deref(msg.SourceSessionID), &pin); err != nil {
			return "", "", false, err
		}
	}
	if arg.Short == nil {
		if _, err := d.identifyRepository(ctx, text, []string{host}); err != nil {
			return "", "", false, err
		}
	}
	return identity.String(), host, pin != "", nil
}

// pinHostsOf is the machines the repositories with short's owner and name are pinned to.
func (d *Daemon) pinHostsOf(short git.OwnerName) ([]string, error) {
	choices, err := d.store.RepositoryChoices()
	if err != nil {
		return nil, err
	}
	hosts := []string{}
	for _, choice := range choices {
		if id, err := git.ParseIdentity(choice.Identity); err == nil && choice.Pinned && id.Owner == short.Owner && id.Name == short.Name {
			hosts = appendOnce(hosts, choice.Host)
		}
	}
	slices.Sort(hosts)
	return hosts, nil
}

func (d *Daemon) repositoryDefaultClone(id git.Identity, host string) string {
	choices, err := d.store.RepositoryChoices()
	if err != nil {
		d.logf("read the default clone of %s: %v", id, err)
		return ""
	}
	for _, choice := range choices {
		if choice.Identity == id.String() && choice.Host == host {
			return choice.DefaultClone
		}
	}
	return ""
}

func (d *Daemon) handleRepositoryPin(client *wsClient, msg *protocol.RepositoryPinMessage) {
	d.sendToClient(client, repositoryChoiceResult(msg.RequestID, d.pinRepository(msg)))
}

func (d *Daemon) pinRepository(msg *protocol.RepositoryPinMessage) error {
	if err := d.requireRepositoryResolver(); err != nil {
		return err
	}
	id, err := git.ParseIdentity(msg.Identity)
	if err != nil {
		return err
	}
	host := ""
	if name := strings.TrimSpace(protocol.Deref(msg.Machine)); name != "" {
		machine, err := d.readMachine(name)
		if err != nil {
			return err
		}
		host = machine.ID()
	}
	return d.store.PinRepository(id.String(), host)
}

func (d *Daemon) handleRepositoryDefaultClone(client *wsClient, msg *protocol.RepositoryDefaultCloneMessage) {
	d.sendToClient(client, repositoryChoiceResult(msg.RequestID, d.setRepositoryDefaultClone(msg)))
}

func (d *Daemon) setRepositoryDefaultClone(msg *protocol.RepositoryDefaultCloneMessage) error {
	if err := d.requireRepositoryResolver(); err != nil {
		return err
	}
	id, err := git.ParseIdentity(msg.Identity)
	if err != nil {
		return err
	}
	machine, err := d.readMachine(msg.Machine)
	if err != nil {
		return err
	}
	return d.store.SetRepositoryDefaultClone(id.String(), machine.ID(), strings.TrimSpace(protocol.Deref(msg.Path)))
}

func repositoryChoiceResult(requestID string, err error) *protocol.RepositoryChoiceResultMessage {
	result := &protocol.RepositoryChoiceResultMessage{Event: protocol.EventRepositoryChoiceResult, RequestID: requestID, Success: err == nil}
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	}
	return result
}

func (d *Daemon) handleRepositoriesRead(client *wsClient, msg *protocol.RepositoriesReadMessage) {
	result := protocol.RepositoriesReadResultMessage{Event: protocol.EventRepositoriesReadResult, RequestID: msg.RequestID, Repositories: []protocol.Repository{}}
	repositories, err := d.readRepositories(d.life.Context())
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success, result.Repositories = true, repositories
	}
	d.sendToClient(client, &result)
}

// readRepositories lists every repository a machine of the home holds or the person chose a place for, once each,
// with every machine as a place for it (D25). A machine whose clones have not answered within routedPickWithin is a
// place whose checkouts are unknown.
func (d *Daemon) readRepositories(ctx context.Context) ([]protocol.Repository, error) {
	if err := d.requireRepositoryResolver(); err != nil {
		return nil, err
	}
	readings, err := d.machineReadings()
	if err != nil {
		return nil, err
	}
	choices, err := d.store.RepositoryChoices()
	if err != nil {
		return nil, err
	}
	ctx, stop := d.answeringWithin(ctx, routedPickTimer, routedPickWithin)
	defer stop()
	scans := d.scanAnswering(ctx, readings)()
	unanswered := context.Cause(ctx)

	repositories := map[git.Identity]*protocol.Repository{}
	repository := func(id git.Identity) *protocol.Repository {
		if r := repositories[id]; r != nil {
			return r
		}
		r := &protocol.Repository{Identity: id.String(), Name: id.Name, Places: make([]protocol.RepositoryPlace, len(readings))}
		for i, reading := range readings {
			r.Places[i] = protocol.RepositoryPlace{Machine: reading.ID, Name: reading.Name, Reach: reading.Reach, Checkouts: []protocol.RepositoryCheckout{}}
			if _, answered := scans[reading.ID]; !answered {
				r.Places[i].Unanswered = protocol.Ptr(cmp.Or(unansweredReason[reading.Reach], errorText(unanswered), "its clones could not be listed"))
			}
		}
		repositories[id] = r
		return r
	}
	place := func(r *protocol.Repository, host string) *protocol.RepositoryPlace {
		for i := range r.Places {
			if r.Places[i].Machine == host {
				return &r.Places[i]
			}
		}
		return nil
	}
	lastUsed := map[string]string{}
	for _, location := range d.store.GetRecentLocations(recentLocationsTripwire, false) {
		host := d.machineOnWire(location.Host).ID()
		for _, path := range []string{location.Path, protocol.Deref(location.RepoRoot)} {
			if key := host + "\x00" + path; path != "" && location.LastSeen > lastUsed[key] {
				lastUsed[key] = location.LastSeen
			}
		}
	}
	for host, scan := range scans {
		for _, checkout := range scan.Checkouts {
			id, ok := git.ParseRemote(checkout.Origin)
			if !ok {
				continue
			}
			r := repository(id)
			if p := place(r, host); p != nil {
				p.Checkouts = append(p.Checkouts, checkout)
			}
			if used := lastUsed[host+"\x00"+checkout.Path]; used > protocol.Deref(r.LastUsed) {
				r.LastUsed = protocol.Ptr(used)
			}
		}
	}
	for _, choice := range choices {
		id, err := git.ParseIdentity(choice.Identity)
		if err != nil {
			continue
		}
		r := repository(id)
		if choice.Pinned {
			r.PinnedTo = protocol.Ptr(choice.Host)
		}
		if p := place(r, choice.Host); p != nil && choice.DefaultClone != "" {
			p.DefaultClone = protocol.Ptr(choice.DefaultClone)
		}
	}
	listed := make([]protocol.Repository, 0, len(repositories))
	for _, r := range repositories {
		listed = append(listed, *r)
	}
	slices.SortFunc(listed, func(a, b protocol.Repository) int {
		return cmp.Or(strings.Compare(protocol.Deref(b.LastUsed), protocol.Deref(a.LastUsed)), strings.Compare(a.Identity, b.Identity))
	})
	return listed, nil
}

func errorText(err error) string {
	if err == nil {
		return ""
	}
	return err.Error()
}
