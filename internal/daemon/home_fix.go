package daemon

import (
	"context"
	"fmt"
	"os"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/store"
	"github.com/victorarias/attn/internal/who"
)

// homeFixRequest is one call of attn home fix: the profile whose list it hands off, and the crew member who takes it,
// or none for a new agent on the home.
type homeFixRequest struct {
	profile string
	member  string
	session protocol.SessionID
	by      who.Actor
}

// source is the session the request came from, for the seed's log, or none from the app or a terminal outside attn.
func (r homeFixRequest) source() *protocol.SessionID {
	if r.session == "" {
		return nil
	}
	return protocol.Ptr(r.session)
}

func (d *Daemon) homeFixCommands() map[string]command.Handler {
	return map[string]command.Handler{
		"home fix": command.Typed(func(ctx context.Context, c command.Caller, a command.HomeFixArgs) (any, error) {
			profile, err := d.resolveGardenProfile(c.Session, c.Profile, "")
			if err != nil {
				return nil, err
			}
			return d.homeFix(ctx, homeFixRequest{profile: profile.ID, member: strings.TrimSpace(a.Crew), session: c.Session, by: d.sessionOrOwner(c.Session)})
		}),
	}
}

func (d *Daemon) handleHomeFixWS(client *wsClient, msg *protocol.HomeFixMessage) {
	response := protocol.HomeFixResultMessage{Event: protocol.EventHomeFixResult, RequestID: msg.RequestID, Success: true}
	request := homeFixRequest{profile: d.profileForClient(client), by: client.caller}
	if member := strings.TrimSpace(protocol.Deref(msg.Member)); member != "" {
		request.member = crew.KeyRefPrefix + member
	}
	result, err := d.homeFix(d.life.Context(), request)
	if err != nil {
		response.Success, response.Error = false, protocol.Ptr(err.Error())
	} else {
		response.Result = result
	}
	d.sendToClient(client, response)
}

// homeFix hands the profile's fix list to an agent as one seed. An open fix seed whose tender's claim holds is named and
// left alone; one nobody holds, such as after its agent's session closed, is handed off again instead of planting another.
func (d *Daemon) homeFix(ctx context.Context, request homeFixRequest) (*protocol.HomeFixResult, error) {
	paths, err := d.homeFixList(request.profile)
	if err != nil {
		return nil, err
	}
	machine, err := d.store.SelfMachine()
	if err != nil {
		return nil, err
	}
	if len(paths) == 0 {
		return nil, protocol.Refuse(protocol.RefusalWrongState, "every path the home's records name exists on %s; there is nothing to fix", machine.Name)
	}
	var member *crew.Member
	if request.member != "" {
		named, err := d.crewMemberNamed(request.profile, request.member)
		if err != nil {
			return nil, err
		}
		if blocked := memberCantStart(named, d.crewBindingLive(named), paths); blocked != "" {
			return nil, protocol.Refuse(protocol.RefusalWrongState, "%s is closed and can't start until its %s exists; fix that path first, or hand the list to another member or a new agent", named.Name, blocked)
		}
		member = &named
	}
	seed, err := d.openFixSeed(request.profile)
	if err != nil {
		return nil, err
	}
	if seed != nil && d.seedClaimHolds(*seed) {
		return &protocol.HomeFixResult{Seed: seed.ID, StepSlug: seed.StepSlug, Tender: d.partyName(seed.Tender), Open: true}, nil
	}
	if seed == nil {
		planted, err := d.plantFixSeed(ctx, request, machine.Name, paths)
		if err != nil {
			return nil, err
		}
		seed = &planted
		d.projectHomePaths()
	}
	result := &protocol.HomeFixResult{Seed: seed.ID, StepSlug: seed.StepSlug}
	if member != nil {
		if err := d.giveFixSeedTo(*member, seed.ID, request); err != nil {
			return nil, err
		}
		result.Tender = member.Name
		return result, nil
	}
	home, err := os.UserHomeDir()
	if err != nil {
		return nil, err
	}
	operation, err := d.startDelegation(ctx, &protocol.DelegateMessage{
		Assignment:      protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindSeed, SeedID: protocol.Ptr(seed.ID)},
		Cwd:             home,
		Host:            protocol.Ptr("home"),
		ProfileID:       protocol.Ptr(request.profile),
		Fallback:        protocol.Ptr(true),
		Label:           protocol.Ptr("Fix paths"),
		SourceSessionID: request.source(),
	}, request.by)
	if err != nil {
		return nil, fmt.Errorf("start an agent on %s for %s: %w", machine.Name, seed.ID, err)
	}
	result.Tender, result.SessionID = "a new agent", protocol.Ptr(operation.SessionID)
	return result, nil
}

// memberCantStart names the member's own folder on the fix list that keeps it from starting, while it is closed.
func memberCantStart(member crew.Member, live bool, paths []protocol.HomePath) string {
	if live {
		return ""
	}
	at := slices.IndexFunc(paths, func(path protocol.HomePath) bool {
		return path.Record == store.HomeBoundCrew && path.ID == member.Key.String() && (path.Field == "home_dir" || path.Field == "cwd")
	})
	if at < 0 {
		return ""
	}
	if paths[at].Field == "home_dir" {
		return "home folder " + paths[at].Path
	}
	return "launch folder " + paths[at].Path
}

// openFixSeed is the profile's fix seed while it is open.
func (d *Daemon) openFixSeed(profile string) (*garden.Seed, error) {
	id := d.store.ProfileSetting(profile, setting.HomeFixSeed.Key)
	if id == "" {
		return nil, nil
	}
	seed, _, err := d.readSeed(id)
	if err != nil || garden.Closed(seed.Status) || seed.ProfileID != profile {
		return nil, nil
	}
	return &seed, nil
}

func (d *Daemon) plantFixSeed(ctx context.Context, request homeFixRequest, machine string, paths []protocol.HomePath) (garden.Seed, error) {
	body := prompts.RenderText("home", "fix-seed", prompts.Values{"machine": machine, "paths": fixSeedEntries(paths)})
	msg := seedPlantRequest{Cmd: cmdSeedPlant, Title: "Fix the home's paths that don't work on " + machine, Body: protocol.Ptr(body), ProfileID: protocol.Ptr(request.profile), SourceSessionID: request.source()}
	planted, _, err := d.plantSeedRequest(ctx, &msg, request.by)
	if err != nil {
		return garden.Seed{}, fmt.Errorf("plant the fix seed: %w", err)
	}
	if err := d.store.SetProfileSetting(request.profile, setting.HomeFixSeed.Key, planted.ID); err != nil {
		return garden.Seed{}, fmt.Errorf("record fix seed %s: %w", planted.ID, err)
	}
	seed, _, err := d.readSeed(planted.ID)
	return seed, err
}

// fixSeedEntries writes the fix list as the seed's body lists it: each path with what breaks and its command.
func fixSeedEntries(paths []protocol.HomePath) string {
	var entries strings.Builder
	for i, path := range paths {
		if i > 0 {
			entries.WriteString("\n")
		}
		fmt.Fprintf(&entries, "- %s: `%s`", homePathTitle(path), path.Path)
		if remote := protocol.Deref(path.Remote); remote != "" {
			fmt.Fprintf(&entries, ", a clone of %s", remote)
		}
		fmt.Fprintf(&entries, "\n  %s\n  Change it with: `%s`", path.Effect, path.Fix)
	}
	return entries.String()
}

// homePathTitle names a path by its record and what the path is to it, as the app's rows do.
func homePathTitle(path protocol.HomePath) string {
	switch {
	case path.Record == store.HomeBoundSetting:
		return "setting " + path.ID
	case path.Record == store.HomeBoundCrew && path.Field == "home_dir":
		return "crew member " + path.Name + ", home folder"
	case path.Record == store.HomeBoundCrew && path.Field == "cwd":
		return "crew member " + path.Name + ", launch folder"
	case path.Record == store.HomeBoundCrew:
		return "crew member " + path.Name + ", context folder"
	case path.Field == "location.path":
		return "automation " + path.Name + ", folder"
	case path.Field == "launch.executable":
		return "automation " + path.Name + ", agent program"
	}
	return "automation " + path.Name + ", clones folder"
}

// giveFixSeedTo makes the member the fix seed's tender, as seed tend --for does, and rings it with a note that hands
// it the seed. The ring reaches the member's mailbox, which starts a closed member and names the seed in its start.
func (d *Daemon) giveFixSeedTo(member crew.Member, seedID string, request homeFixRequest) error {
	source := request.source()
	tend := &protocol.SeedTransitionMessage{Cmd: protocol.CmdSeedTransition, SeedID: seedID, Verb: string(garden.VerbTend), Assignee: protocol.Ptr(member.Name), ProfileID: protocol.Ptr(request.profile), SourceSessionID: source}
	if _, err := d.seedTransition(tend, request.by); err != nil {
		return err
	}
	text := prompts.RenderText("home", "fix-assigned", prompts.Values{"seed_id": seedID})
	note := &protocol.SeedNoteMessage{Cmd: protocol.CmdSeedNote, SeedID: seedID, Body: text, Ring: protocol.Ptr(true), ProfileID: protocol.Ptr(request.profile), SourceSessionID: source}
	if _, err := d.seedNote(note, request.by); err != nil {
		return fmt.Errorf("%s tends %s, but the note that hands it the seed failed: %w", member.Name, seedID, err)
	}
	return nil
}
