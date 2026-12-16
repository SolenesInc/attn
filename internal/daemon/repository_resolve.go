package daemon

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"path/filepath"
	"slices"
	"sort"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
)

type foundRepository struct {
	Identity git.Identity
	Scans    map[string]protocol.RepositoryScan
}

type repositoryWant struct {
	ReuseBranch string
}

func (d *Daemon) requireRepositoryResolver() error {
	if !d.on(setting.RepositoryResolverEnabled) {
		return setting.RepositoryResolverEnabled.Refusal()
	}
	return nil
}

// On 2026-12-05 a re-check of the index took 2.7 to 4.4 ms on the Mac (343 checkouts), 13 to 17 ms on ai-sandbox
// (1,343) and 7 to 22 ms on oma (497); a first scan 17 to 177 ms. An outpost adds an ssh round trip of 20 to 106 ms
// (plot s-99kvcf F10).
const repositoryScanTripwire = 10 * time.Second

const repositoryScanTimer stepclock.Name = "repository-scan"

// scanMachine is host's clones. A scan already running for host answers every caller that asks while it runs, and it
// runs to repositoryScanTripwire whether or not they stay, so a machine that answers late is not walked twice.
func (d *Daemon) scanMachine(ctx context.Context, host string) (protocol.RepositoryScan, error) {
	return d.repositoryScans().Do(ctx, host, func(ctx context.Context) (protocol.RepositoryScan, error) {
		started := d.clock.Now()
		scan, err := d.askScan(ctx, host)
		if err == nil {
			d.recordScan(host, len(scan.Checkouts), d.clock.Now().Sub(started))
		}
		return scan, err
	})
}

func (d *Daemon) askScan(ctx context.Context, host string) (protocol.RepositoryScan, error) {
	paths, _ := d.recentRepositories(host)
	name := d.repositoryMachineName(host)
	expired := fmt.Errorf("%s did not answer repository_scan within %s", name, repositoryScanTripwire)
	ctx, cancel := context.WithCancelCause(ctx)
	defer cancel(nil)
	deadline := d.clock.AfterFunc(repositoryScanTimer, repositoryScanTripwire, func() { cancel(expired) })
	defer deadline.Stop()
	scan, err := Call[protocol.RepositoryScan](ctx, d.router(), protocol.RepositoryScanMessage{Cmd: protocol.CmdRepositoryScan, Host: host, Paths: paths})
	if err != nil && errors.Is(context.Cause(ctx), expired) {
		return scan, expired
	}
	if err != nil {
		return scan, fmt.Errorf("list the repositories on %s: %w", name, err)
	}
	return scan, nil
}

func (d *Daemon) repositoryScans() *sharedCalls[string, protocol.RepositoryScan] {
	d.repositoryScanMu.Lock()
	defer d.repositoryScanMu.Unlock()
	if d.scanningRepositories == nil {
		d.scanningRepositories = newDetachedSharedCalls[string, protocol.RepositoryScan](&d.life, "repositoryScan")
	}
	return d.scanningRepositories
}

func (d *Daemon) recordScan(host string, count int, took time.Duration) {
	d.repositoryScanMu.Lock()
	defer d.repositoryScanMu.Unlock()
	if d.lastScans == nil {
		d.lastScans = map[string]protocol.MachineClones{}
	}
	d.lastScans[host] = protocol.MachineClones{Count: count, TookMs: int(took.Milliseconds()), Slow: took > routedPickWithin}
}

func (d *Daemon) lastScan(host string) *protocol.MachineClones {
	d.repositoryScanMu.Lock()
	defer d.repositoryScanMu.Unlock()
	if scan, ok := d.lastScans[host]; ok {
		return &scan
	}
	return nil
}

// The home held 60 recent locations across two machines in 2026-11 (plot s-99kvcf F5).
const recentLocationsTripwire = 100000

func (d *Daemon) recentRepositories(host string) ([]string, map[string]int) {
	return d.recentRepositoriesIn(d.store.GetRecentLocations(recentLocationsTripwire, false), host)
}

func (d *Daemon) recentRepositoriesIn(locations []*protocol.RecentLocation, host string) ([]string, map[string]int) {
	paths, uses := []string{}, map[string]int{}
	for _, location := range locations {
		if d.machineOnWire(location.Host).ID() != host {
			continue
		}
		root := cmp.Or(protocol.Deref(location.RepoRoot), location.Path)
		if _, seen := uses[root]; !seen {
			paths = append(paths, root)
		}
		uses[root] += location.UseCount
	}
	return paths, uses
}

func (d *Daemon) repositoryMachineName(host string) string {
	return cmp.Or(d.machineNamesByHost()[protocol.Deref(d.store.WireHost(host))], host)
}

func (d *Daemon) identifyRepository(ctx context.Context, text string, hosts []string) (foundRepository, error) {
	found := foundRepository{Scans: map[string]protocol.RepositoryScan{}}
	arg, err := git.ParseRepoArg(text)
	var bare *git.BareNameError
	if errors.As(err, &bare) {
		if err := d.scanMachines(ctx, &found, hosts); err != nil {
			return found, err
		}
		return found, d.bareNameRefusal(found, bare)
	}
	if err != nil {
		return found, err
	}
	if err := d.scanMachines(ctx, &found, hosts); err != nil {
		return found, err
	}
	if arg.Short == nil {
		found.Identity = arg.Identity
		return found, nil
	}
	named := func(id git.Identity) bool { return id.Owner == arg.Short.Owner && id.Name == arg.Short.Name }
	matches, remoteMatches := map[git.Identity][]string{}, map[git.Identity][]string{}
	for host, scan := range found.Scans {
		for _, checkout := range scan.Checkouts {
			for _, id := range identitiesOf(checkout) {
				switch {
				case !named(id):
				case holdsAsOrigin(checkout, id):
					matches[id] = appendOnce(matches[id], d.repositoryMachineName(host))
				default:
					remoteMatches[id] = appendOnce(remoteMatches[id], d.repositoryMachineName(host))
				}
			}
		}
	}
	if len(matches) == 0 {
		matches = remoteMatches
	}
	switch len(matches) {
	case 0:
		found.Identity = git.Identity{Host: defaultForge, Owner: arg.Short.Owner, Name: arg.Short.Name}
	case 1:
		for id := range matches {
			found.Identity = id
		}
	default:
		names, holders := []string{}, map[string]bool{}
		for id, machines := range matches {
			names = append(names, id.String())
			for _, machine := range machines {
				holders[machine] = true
			}
		}
		sort.Strings(names)
		return found, fmt.Errorf("%s/%s matches %d repositories on %s. Name one in full: %s",
			arg.Short.Owner, arg.Short.Name, len(names), strings.Join(sortedKeys(holders), " and "), strings.Join(names, ", "))
	}
	return found, nil
}

const defaultForge = "github.com"

func (d *Daemon) scanMachines(ctx context.Context, found *foundRepository, hosts []string) error {
	for _, host := range appendOnce(slices.Clone(hosts), d.here().ID()) {
		scan, err := d.scanMachine(ctx, host)
		if err != nil {
			return err
		}
		found.Scans[host] = scan
	}
	return nil
}

func (d *Daemon) bareNameRefusal(found foundRepository, bare *git.BareNameError) error {
	places := map[string][]string{}
	for _, host := range sortedKeys(found.Scans) {
		for _, checkout := range found.Scans[host].Checkouts {
			for _, id := range identitiesOf(checkout) {
				if id.Name == bare.Name && checkout.MainRepo == nil {
					places[id.String()] = append(places[id.String()], d.repositoryMachineName(host)+":"+checkout.Path)
				}
			}
		}
	}
	if len(places) == 0 {
		return bare
	}
	candidates := []string{}
	for _, id := range sortedKeys(places) {
		candidates = append(candidates, fmt.Sprintf("%s (%s)", id, strings.Join(places[id], ", ")))
	}
	return fmt.Errorf("%q names no owner; pass one of %s", bare.Name, strings.Join(candidates, ", "))
}

func (d *Daemon) placeRepository(ctx context.Context, found foundRepository, host string, want repositoryWant, progress func(string)) (protocol.RepositoryPlacement, error) {
	id := found.Identity
	scan, scanned := found.Scans[host]
	if !scanned {
		var err error
		if scan, err = d.scanMachine(ctx, host); err != nil {
			return protocol.RepositoryPlacement{}, err
		}
	}
	_, uses := d.recentRepositories(host)
	placement := protocol.RepositoryPlacement{Identity: id.String(), Host: host, Others: []string{}}
	clones, checkouts := clonesOf(scan, id)
	others := func(chosen string) []string {
		rest := []string{}
		for _, clone := range clones {
			if clone != chosen {
				rest = append(rest, clone)
			}
		}
		return rest
	}
	if want.ReuseBranch != "" {
		onBranch := []string{}
		for _, checkout := range checkouts {
			if checkout.Branch == want.ReuseBranch {
				onBranch = append(onBranch, checkout.Path)
			}
		}
		if len(onBranch) > 0 {
			placement.Path = mostUsed(onBranch, checkouts, uses)
			placement.Rule = "it has " + want.ReuseBranch + " checked out"
			placement.Others = others(placement.Path)
			return placement, nil
		}
	}
	if path, rule := openedClone(id, checkouts, d.repositoryDefaultClone(id, host), uses); path != "" {
		placement.Path, placement.Rule, placement.Others = path, rule, others(path)
		return placement, nil
	}
	if path, renamedFrom := d.renamedClone(ctx, id, scan); path != "" {
		placement.Path, placement.RenamedFrom = path, protocol.Ptr(renamedFrom.String())
		placement.Rule = fmt.Sprintf("its origin still names %s, which is now %s", renamedFrom, id)
		return placement, nil
	}
	landing, rule := landingFolder(scan, id)
	url, err := d.cloneTransport(ctx, scan, id, host)
	if err != nil {
		return placement, err
	}
	name := d.repositoryMachineName(host)
	progress(fmt.Sprintf("cloning %s to %s on %s", url, landing, name))
	cloned, err := Call[protocol.RepositoryCloneResult](ctx, d.router(), protocol.RepositoryCloneMessage{
		Cmd: protocol.CmdRepositoryClone, Host: host, Identity: id.String(), URL: url, Path: landing,
	})
	if err != nil {
		return placement, d.cloneRefusal(ctx, found, id, host, url, err)
	}
	placement.Path, placement.ClonedFrom, placement.Rule = cloned.Path, protocol.Ptr(url), rule
	return placement, nil
}

// clonesOf lists the clones and checkouts that hold id, as their origin or as another remote, such as the upstream of a
// fork's clone.
func clonesOf(scan protocol.RepositoryScan, id git.Identity) ([]string, []protocol.RepositoryCheckout) {
	clones, checkouts := []string{}, []protocol.RepositoryCheckout{}
	for _, checkout := range scan.Checkouts {
		if slices.Contains(identitiesOf(checkout), id) {
			checkouts = append(checkouts, checkout)
			if checkout.MainRepo == nil {
				clones = append(clones, checkout.Path)
			}
		}
	}
	return clones, checkouts
}

// openedClone is the clone of id that a start on a machine opens when no branch chooses one, and why: the machine's
// default clone while its checkouts list it, else the most used clone that holds id as its origin, else the most used
// that holds id at all. checkouts are the machine's checkouts that hold id; uses counts the starts in each folder.
// Empty when the machine has no clone of id.
func openedClone(id git.Identity, checkouts []protocol.RepositoryCheckout, defaultClone string, uses map[string]int) (string, string) {
	if defaultClone != "" && slices.ContainsFunc(checkouts, func(checkout protocol.RepositoryCheckout) bool { return checkout.Path == defaultClone }) {
		return defaultClone, "the default clone"
	}
	clones, ownClones := []string{}, []string{}
	for _, checkout := range checkouts {
		if checkout.MainRepo != nil {
			continue
		}
		clones = append(clones, checkout.Path)
		if holdsAsOrigin(checkout, id) {
			ownClones = append(ownClones, checkout.Path)
		}
	}
	switch {
	case len(clones) == 0:
		return "", ""
	case len(ownClones) == 0:
		return mostUsed(clones, checkouts, uses), "its remote names " + id.String()
	case len(ownClones) == 1:
		return ownClones[0], "the only clone"
	}
	return mostUsed(ownClones, checkouts, uses), fmt.Sprintf("the most used of %d clones", len(ownClones))
}

// mostUsed is the path of paths with the most starts in it and its worktrees, then the shortest.
func mostUsed(paths []string, checkouts []protocol.RepositoryCheckout, uses map[string]int) string {
	useOf := func(path string) int {
		total := uses[path]
		for _, checkout := range checkouts {
			if protocol.Deref(checkout.MainRepo) == path {
				total += uses[checkout.Path]
			}
		}
		return total
	}
	return slices.MinFunc(paths, func(a, b string) int {
		return cmp.Or(useOf(b)-useOf(a), len(a)-len(b), strings.Compare(a, b))
	})
}

// identitiesOf are the repositories a checkout holds: its origin's, then its other remotes'.
func identitiesOf(checkout protocol.RepositoryCheckout) []git.Identity {
	held := []git.Identity{}
	for _, remote := range append([]string{checkout.Origin}, checkout.OtherRemotes...) {
		if id, ok := git.ParseRemote(remote); ok && !slices.Contains(held, id) {
			held = append(held, id)
		}
	}
	return held
}

func holdsAsOrigin(checkout protocol.RepositoryCheckout, id git.Identity) bool {
	found, ok := git.ParseRemote(checkout.Origin)
	return ok && found == id
}

func landingFolder(scan protocol.RepositoryScan, id git.Identity) (string, string) {
	parents := map[string]int{}
	for _, checkout := range scan.Checkouts {
		if found, ok := git.ParseRemote(checkout.Origin); ok && checkout.MainRepo == nil && found.Host == id.Host && found.Owner == id.Owner {
			parents[filepath.Dir(checkout.Path)]++
		}
	}
	if len(parents) == 0 {
		return filepath.Join(scan.ProjectsDirectory, id.Name), "cloned into projects_directory"
	}
	parent := slices.MinFunc(sortedKeys(parents), func(a, b string) int { return cmp.Or(parents[b]-parents[a], len(a)-len(b)) })
	return filepath.Join(parent, id.Name), fmt.Sprintf("cloned next to %s/%s's clones", id.Host, id.Owner)
}

func (d *Daemon) cloneTransport(ctx context.Context, scan protocol.RepositoryScan, id git.Identity, host string) (string, error) {
	prefix := transportPrefix(scan, id.Host)
	if prefix == "" && host != d.here().ID() {
		home, err := d.scanMachine(ctx, d.here().ID())
		if err != nil {
			return "", err
		}
		prefix = transportPrefix(home, id.Host)
	}
	return cmp.Or(prefix, "https://"+id.Host+"/") + id.Owner + "/" + id.Name + ".git", nil
}

func transportPrefix(scan protocol.RepositoryScan, forge string) string {
	counts := map[string]int{}
	for _, checkout := range scan.Checkouts {
		if id, ok := git.ParseRemote(checkout.Origin); ok && checkout.MainRepo == nil && id.Host == forge {
			if prefix := originPrefix(checkout.Origin); prefix != "" {
				counts[prefix]++
			}
		}
	}
	if len(counts) == 0 {
		return ""
	}
	return slices.MinFunc(sortedKeys(counts), func(a, b string) int { return counts[b] - counts[a] })
}

func originPrefix(origin string) string {
	trimmed := strings.TrimSuffix(strings.TrimRight(strings.TrimSpace(origin), "/"), ".git")
	nameAt := strings.LastIndex(trimmed, "/")
	if nameAt <= 0 {
		return ""
	}
	ownerAt := strings.LastIndexAny(trimmed[:nameAt], "/:")
	if ownerAt < 0 {
		return ""
	}
	return trimmed[:ownerAt+1]
}

func (d *Daemon) cloneRefusal(ctx context.Context, found foundRepository, id git.Identity, host, url string, failure error) error {
	name := d.repositoryMachineName(host)
	message := fmt.Sprintf("cloning %s on %s failed: %s", url, name, strings.ReplaceAll(failure.Error(), "on this machine", "on "+name))
	if home := d.here().ID(); host != home {
		if _, scanned := found.Scans[home]; !scanned {
			if scan, err := d.scanMachine(ctx, home); err == nil {
				found.Scans[home] = scan
			}
		}
	}
	holders := []string{}
	for _, other := range sortedKeys(found.Scans) {
		if clones, _ := clonesOf(found.Scans[other], id); other != host && len(clones) > 0 {
			holders = append(holders, d.repositoryMachineName(other))
		}
	}
	if len(holders) > 0 {
		message += fmt.Sprintf(". It is cloned on %s: pass --host %s", strings.Join(holders, " and "), holders[0])
	}
	return errors.New(message)
}

func (d *Daemon) renamedClone(ctx context.Context, id git.Identity, scan protocol.RepositoryScan) (string, git.Identity) {
	if d.ghRegistry == nil {
		return "", git.Identity{}
	}
	client, ok := d.ghRegistry.Get(id.Host)
	if !ok {
		return "", git.Identity{}
	}
	var held []git.Identity
	paths := map[git.Identity]string{}
	for _, checkout := range scan.Checkouts {
		if found, ok := git.ParseRemote(checkout.Origin); ok && checkout.MainRepo == nil && found.Host == id.Host {
			if _, seen := paths[found]; !seen {
				held = append(held, found)
			}
			paths[found] = checkout.Path
		}
	}
	if len(held) == 0 {
		return "", git.Identity{}
	}
	var query strings.Builder
	query.WriteString("query {")
	for i, found := range held {
		fmt.Fprintf(&query, " r%d: repository(owner: %q, name: %q) { nameWithOwner }", i, found.Owner, found.Name)
	}
	query.WriteString(" }")
	raw, err := client.GraphQL(ctx, query.String(), nil)
	if err != nil && len(raw) == 0 {
		d.logf("repository rename check for %s: %v", id, err)
		return "", git.Identity{}
	}
	var answer struct {
		Data map[string]*struct {
			NameWithOwner string `json:"nameWithOwner"`
		} `json:"data"`
	}
	if err := json.Unmarshal(raw, &answer); err != nil {
		d.logf("repository rename check for %s: %v", id, err)
		return "", git.Identity{}
	}
	want := strings.ToLower(id.Owner + "/" + id.Name)
	for i, found := range held {
		if now := answer.Data[fmt.Sprintf("r%d", i)]; now != nil && strings.ToLower(now.NameWithOwner) == want {
			return paths[found], found
		}
	}
	return "", git.Identity{}
}

func (d *Daemon) handleRepositoryResolve(client *wsClient, msg *protocol.RepositoryResolveMessage) {
	result := protocol.RepositoryResolveResultMessage{Event: protocol.EventRepositoryResolveResult, RequestID: msg.RequestID}
	placement, identity, err := d.resolveRepository(d.life.Context(), msg)
	if err != nil {
		result.Error = protocol.Ptr(err.Error())
	} else {
		result.Success, result.Identity = true, protocol.Ptr(identity)
		result.Placement = placement
	}
	d.sendToClient(client, &result)
}

func (d *Daemon) resolveRepository(ctx context.Context, msg *protocol.RepositoryResolveMessage) (*protocol.RepositoryPlacement, string, error) {
	if err := d.requireRepositoryResolver(); err != nil {
		return nil, "", err
	}
	host := d.here().ID()
	if name := strings.TrimSpace(protocol.Deref(msg.Host)); name != "" {
		machine, err := d.readMachine(name)
		if err != nil {
			return nil, "", err
		}
		host = machine.ID()
	}
	found, err := d.identifyRepository(ctx, msg.Repo, []string{host})
	if err != nil || !msg.Place {
		return nil, found.Identity.String(), err
	}
	placement, err := d.placeRepository(ctx, found, host, repositoryWant{}, func(string) {})
	if err != nil {
		return nil, "", err
	}
	return &placement, found.Identity.String(), nil
}

func appendOnce(list []string, value string) []string {
	if slices.Contains(list, value) {
		return list
	}
	return append(list, value)
}

func sortedKeys[V any](m map[string]V) []string {
	keys := make([]string, 0, len(m))
	for key := range m {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys
}
