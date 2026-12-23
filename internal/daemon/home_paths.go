package daemon

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"slices"
	"strconv"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/crew"
	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/homemove"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

const (
	homePathFollows = "follows"
	homePathSame    = "same"
	homePathMissing = "missing"
)

type homeBoundPath struct {
	store.HomeBoundPath
	remote string
}

func (d *Daemon) readHomeBoundPaths(ctx context.Context) ([]homeBoundPath, error) {
	paths, err := d.store.HomeBoundPaths()
	if err != nil {
		return nil, err
	}
	expanded := make([]string, len(paths))
	var unique []string
	indexByDir := make(map[string]int, len(paths))
	for i, path := range paths {
		dir := attngit.ExpandPath(path.Path)
		expanded[i] = dir
		if _, seen := indexByDir[dir]; !seen {
			indexByDir[dir] = len(unique)
			unique = append(unique, dir)
		}
	}
	remotes := make([]string, len(unique))
	var wait sync.WaitGroup
	for i, dir := range unique {
		wait.Add(1)
		if !d.life.Go("homeBoundPathRemote", func() {
			defer wait.Done()
			remotes[i] = d.folderRemote(ctx, dir)
		}) {
			wait.Done()
		}
	}
	wait.Wait()
	read := make([]homeBoundPath, len(paths))
	for i, path := range paths {
		read[i] = homeBoundPath{path, remotes[indexByDir[expanded[i]]]}
	}
	return read, nil
}

func (d *Daemon) folderRemote(ctx context.Context, dir string) string {
	if info, err := os.Stat(dir); err != nil || !info.IsDir() {
		return ""
	}
	remote, _ := gitValue(ctx, d.gitExecution(), gitTask{Kind: gitTaskRepositoryInfo, Lane: gitInteractive}, func(ctx context.Context, client *attngit.Client) (string, error) {
		return client.RepositoryOrigin(ctx, dir), nil
	})
	return remote
}

func pathsExist(paths []string) []bool {
	exists := make([]bool, len(paths))
	for i, path := range paths {
		_, err := os.Stat(attngit.ExpandPath(path))
		exists[i] = err == nil
	}
	return exists
}

func checkedHomePaths(paths []homeBoundPath, remaps []store.PathRemap, exists []bool, sourceHome string, profileNames map[string]string) []protocol.HomePath {
	checked := make([]protocol.HomePath, 0, len(paths))
	for i, path := range paths {
		row := homePath(path.HomeBoundPath, paths, profileNames)
		switch to, follows := store.FollowNotebook(store.ExpandFromHome(path.Path, sourceHome), remaps); {
		case follows:
			row.State, row.To = homePathFollows, protocol.Ptr(to)
		case i < len(exists) && exists[i]:
			row.State = homePathSame
		default:
			row.State = homePathMissing
			row.Remote = optionalText(path.remote)
		}
		checked = append(checked, row)
	}
	return checked
}

func (d *Daemon) homeFixList(profile string) ([]protocol.HomePath, error) {
	stored, err := d.store.HomeBoundPaths()
	if err != nil {
		return nil, err
	}
	paths := slices.DeleteFunc(stored, func(path store.HomeBoundPath) bool {
		return profile != "" && path.Profile != "" && path.Profile != profile
	})
	profileNames := d.homePathProfileNames()
	var moved []protocol.HomePath
	if record, found, err := homemove.Latest(d.dataRoot); err == nil && found {
		moved = record.Paths
	}
	all := make([]homeBoundPath, len(paths))
	for i, path := range paths {
		all[i].HomeBoundPath = path
	}
	exists := pathsExist(pathValues(paths))
	missing := []protocol.HomePath{}
	for i, path := range paths {
		if exists[i] {
			continue
		}
		row := homePath(path, all, profileNames)
		row.State = homePathMissing
		if at := slices.IndexFunc(moved, func(m protocol.HomePath) bool { return sameHomePath(m, row) }); at >= 0 {
			row.Remote = moved[at].Remote
		}
		missing = append(missing, row)
	}
	return missing, nil
}

func (d *Daemon) homePathProfileNames() map[string]string {
	live, err := d.store.ListProfiles(false)
	if err != nil || len(live) <= 1 {
		return nil
	}
	names := make(map[string]string, len(live))
	for _, profile := range live {
		if profile.Name != "" {
			names[profile.ID] = profile.Name
		} else {
			names[profile.ID] = profile.ID
		}
	}
	return names
}

func pathValues(paths []store.HomeBoundPath) []string {
	values := make([]string, len(paths))
	for i, path := range paths {
		values[i] = path.Path
	}
	return values
}

func sameHomePath(a, b protocol.HomePath) bool {
	return a.Record == b.Record && a.ID == b.ID && a.Field == b.Field && a.Path == b.Path
}

func homePath(path store.HomeBoundPath, all []homeBoundPath, profileNames map[string]string) protocol.HomePath {
	return protocol.HomePath{Record: path.Record, ID: path.ID, Name: path.Name, Field: path.Field, Path: path.Path, Effect: homePathEffect(path), Fix: homePathFix(path, all, profileNames)}
}

func homePathEffect(path store.HomeBoundPath) string {
	switch {
	case path.Record == store.HomeBoundCrew && path.Field == "home_dir":
		return path.Name + " can't start or file its letter."
	case path.Record == store.HomeBoundCrew && path.Field == "cwd":
		return path.Name + " can't start."
	case path.Record == store.HomeBoundCrew:
		return path.Name + " starts without this context folder."
	case path.Record == store.HomeBoundAutomation && path.Field == "launch.executable":
		return path.Name + "'s runs can't start their agent."
	}
	return path.Name + "'s runs fail."
}

func homePathFix(path store.HomeBoundPath, all []homeBoundPath, profileNames map[string]string) string {
	if path.Record == store.HomeBoundCrew {
		set := "attn crew set " + shellQuote(path.Name)
		if name := profileNames[path.Profile]; name != "" {
			set += " --profile " + shellQuote(name)
		}
		switch path.Field {
		case "home_dir":
			return set + " --home <folder>"
		case "cwd":
			return set + " --cwd <folder>"
		}
		for _, other := range all {
			if other.Record == path.Record && other.ID == path.ID && strings.HasPrefix(other.Field, "awareness_dirs[") {
				dir := shellQuote(other.Path)
				if other.Field == path.Field {
					dir = "<folder>"
				}
				set += " --awareness-dir " + dir
			}
		}
		return set
	}
	placeholder := "<folder>"
	if path.Field == "launch.executable" {
		placeholder = "<file>"
	}
	set := "attn automation set " + path.ID
	if name := profileNames[path.Profile]; name != "" {
		set += " --profile " + shellQuote(name)
	}
	return set + " --path " + path.Field + "=" + placeholder
}

func (d *Daemon) homePathsCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"home paths": command.Typed(func(_ context.Context, c command.Caller, _ command.HomePathsArgs) (any, error) {
			paths, err := d.homeFixList(c.Profile)
			if err != nil {
				return nil, err
			}
			result := protocol.HomePathsResult{Paths: paths}
			if profile, err := d.resolveGardenProfile(c.Session, c.Profile, ""); err == nil {
				result.FixSeed = d.fixSeedID(profile.ID)
			}
			return result, nil
		}),
	}
}

func (d *Daemon) registerHomeCommands(commands *commandRegistry) {
	onSocketCall(commands, protocol.CmdJoinHome, servedInRecovery, d.handleJoinHome)
	onSocket(commands, protocol.CmdHomeDialStatus, servedInRecovery, d.handleHomeDialStatus)
	onSocketCall(commands, protocol.CmdHomeMove, servedInRecovery, d.handleHomeMove)
	onSocket(commands, protocol.CmdHomeMoveStatus, servedInRecovery, d.handleHomeMoveStatus)
	onSocketCall(commands, protocol.CmdHomeMoveRollback, servedInRecovery, d.handleHomeMoveRollback)
	onSocket(commands, protocol.CmdDropOutpostCopy, servedInRecovery, func(conn net.Conn, _ *protocol.DropOutpostCopyMessage) { d.sendOutcome(conn, d.dropStaleCopy()) })
	onApp(commands, protocol.CmdHomeMove, besideClient, servedInRecovery, d.handleHomeMoveRequestWS)
	onApp(commands, protocol.CmdHomeMoveStatus, besideClient, servedInRecovery, d.handleHomeMoveStatusWS).quiet()
	onApp(commands, protocol.CmdHomeMoveRollback, besideClient, servedInRecovery, d.handleHomeMoveRollbackWS)
	onApp(commands, protocol.CmdHomePaths, besideClient, servedInRecovery, d.handleHomePathsWS).quiet()
	onApp(commands, protocol.CmdHomePathSet, besideClient, servedInRecovery, d.handleHomePathSetWS)
	onApp(commands, protocol.CmdHomeFix, besideClient, servedInRecovery, d.handleHomeFixWS)
}

func (d *Daemon) handleHomePathsWS(client *wsClient, msg *protocol.HomePathsMessage) {
	profile := client.selectedProfile()
	result, err := d.homePathsResult(profile)
	if err != nil {
		d.logf("home paths: %v", err)
		result = protocol.HomePathsResultMessage{Event: protocol.EventHomePathsResult, Paths: []protocol.HomePath{}, FixSeed: d.fixSeedID(profile)}
	}
	result.RequestID = msg.RequestID
	d.sendToClient(client, result)
}

func (d *Daemon) homePathsResult(profile string) (protocol.HomePathsResultMessage, error) {
	paths, err := d.homeFixList(profile)
	if err != nil {
		return protocol.HomePathsResultMessage{}, err
	}
	return protocol.HomePathsResultMessage{Event: protocol.EventHomePathsResult, Paths: paths, FixSeed: d.fixSeedID(profile)}, nil
}

func (d *Daemon) fixSeedID(profile string) *string {
	if seed, _ := d.openFixSeed(profile); seed != nil {
		return protocol.Ptr(seed.ID)
	}
	return nil
}

type homePathsPush struct {
	mu      sync.Mutex
	running bool
	again   bool
}

func (d *Daemon) projectHomePaths() {
	if !d.home.Active() {
		return
	}
	d.projectSnapshot("home_paths", func() {
		push := &d.home.homePathsPush
		push.mu.Lock()
		defer push.mu.Unlock()
		if push.running {
			push.again = true
			return
		}
		push.running = d.life.Go("home-paths-push", d.pushHomePaths)
	})
}

func (d *Daemon) pushHomePaths() {
	push := &d.home.homePathsPush
	for {
		d.sendHomePathsToEachApp()
		push.mu.Lock()
		if !push.again {
			push.running = false
			push.mu.Unlock()
			return
		}
		push.again = false
		push.mu.Unlock()
	}
}

func (d *Daemon) sendHomePathsToEachApp() {
	if d.wsHub == nil {
		return
	}
	results := map[string]*protocol.HomePathsResultMessage{}
	d.wsHub.ForEachClient(func(client *wsClient) {
		profile := client.selectedProfile()
		result, read := results[profile]
		if !read {
			if listed, err := d.homePathsResult(profile); err != nil {
				d.logf("home paths for profile %s: %v", profile, err)
			} else {
				result = &listed
			}
			results[profile] = result
		}
		if result != nil {
			d.sendToClient(client, *result)
		}
	})
}

func (d *Daemon) handleHomePathSetWS(client *wsClient, msg *protocol.HomePathSetMessage) {
	result := protocol.HomePathSetResultMessage{Event: protocol.EventHomePathSetResult, RequestID: msg.RequestID, Success: true}
	if err := d.setHomePath(d.life.Context(), client.selectedProfile(), msg); err != nil {
		result.Success, result.Error = false, protocol.Ptr(err.Error())
	}
	d.sendToClient(client, result)
}

func (d *Daemon) setHomePath(ctx context.Context, scope string, msg *protocol.HomePathSetMessage) error {
	switch msg.Record {
	case store.HomeBoundCrew:
		member, _, err := d.crewMember(msg.ID)
		if err != nil {
			return err
		}
		if scope != "" && member.ProfileID != scope {
			return fmt.Errorf("crew member %s belongs to another profile", msg.ID)
		}
		set := &protocol.CrewSetMessage{Member: crew.KeyRefPrefix + member.Key.String(), ProfileID: protocol.Ptr(member.ProfileID)}
		switch {
		case msg.Field == "home_dir":
			set.Home = protocol.Ptr(msg.Path)
		case msg.Field == "cwd":
			set.Cwd = protocol.Ptr(msg.Path)
		default:
			at, err := awarenessIndex(msg.Field, len(member.AwarenessDirs))
			if err != nil {
				return err
			}
			set.AwarenessDirs = slices.Clone(member.AwarenessDirs)
			set.AwarenessDirs[at] = msg.Path
		}
		_, conflict, err := d.crewSet(set)
		if conflict {
			return errors.New("the member changed while it was saved; try again")
		}
		return err
	case store.HomeBoundAutomation:
		id, err := strconv.Atoi(msg.ID)
		if err != nil {
			return fmt.Errorf("automation id %q: %w", msg.ID, err)
		}
		_, err = d.setAutomationPaths(ctx, id, scope, map[string]string{msg.Field: msg.Path}, "")
		return err
	}
	return fmt.Errorf("record %q holds no home-bound path", msg.Record)
}

func awarenessIndex(field string, count int) (int, error) {
	digits, found := strings.CutPrefix(field, "awareness_dirs[")
	digits, closed := strings.CutSuffix(digits, "]")
	at, err := strconv.Atoi(digits)
	if !found || !closed || err != nil || at < 0 || at >= count {
		return 0, fmt.Errorf("the member has no context folder %s", field)
	}
	return at, nil
}

func (d *Daemon) setAutomationPaths(ctx context.Context, id int, scope string, paths map[string]string, by protocol.SessionID) (*store.AutomationDefinition, error) {
	definition, err := d.profileStore(scope).GetAutomationDefinition(id)
	if err != nil {
		return nil, err
	}
	if definition == nil {
		return nil, fmt.Errorf("automation %d does not exist", id)
	}
	var spec automation.DefinitionSpec
	if err := json.Unmarshal([]byte(definition.SpecJSON), &spec); err != nil {
		return nil, fmt.Errorf("parse stored definition %d: %w", id, err)
	}
	for field, path := range paths {
		if err := setAutomationPath(&spec, field, path); err != nil {
			return nil, err
		}
	}
	spec.ID = definition.ID
	raw, err := automation.MarshalDefinitionYAML(spec)
	if err != nil {
		return nil, err
	}
	return d.automationApplyWithGuards(ctx, string(raw), definition.ProfileID, scope, &definition.ID, &definition.Revision, nil, by)
}

func setAutomationPath(spec *automation.DefinitionSpec, field, path string) error {
	sources := &spec.Location.RepositorySources
	switch field {
	case "location.path":
		spec.Location.Path = path
		return nil
	case "repository_sources.default.path":
		sources.Default.Path = path
		return nil
	case "launch.executable":
		spec.Launch.Executable = path
		return nil
	}
	repository, found := strings.CutPrefix(field, "repository_sources.overrides.")
	repository, named := strings.CutSuffix(repository, ".path")
	override, overridden := sources.Overrides[repository]
	if !found || !named || !overridden {
		return fmt.Errorf("the automation has no path %s; name location.path, repository_sources.default.path, repository_sources.overrides.<repository>.path or launch.executable", field)
	}
	override.Path = path
	sources.Overrides[repository] = override
	return nil
}
