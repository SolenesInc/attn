package daemon

import (
	"encoding/json"
	"errors"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/who"
)

func (d *Daemon) resolveGardenProfile(sessionID protocol.SessionID, requested string, selected string) (profiles.Profile, error) {
	if sessionID = protocol.TrimID(sessionID); sessionID != "" {
		caller, err := d.callerProfile(sessionID)
		if err != nil {
			return profiles.Profile{}, err
		}
		if strings.TrimSpace(requested) != "" {
			chosen, err := d.resolveGardenProfile("", requested, "")
			if err != nil {
				return profiles.Profile{}, err
			}
			if chosen.ID != caller.ID {
				return profiles.Profile{}, protocol.Refuse(protocol.RefusalInvalidInput, "source session belongs to profile %q (%s); --profile names profile %q (%s)", caller.Name, caller.ID, chosen.Name, chosen.ID)
			}
		}
		return caller, nil
	}
	if selected != "" {
		return d.store.LiveProfile(selected)
	}
	live, err := d.store.ListProfiles(false)
	if err != nil {
		return profiles.Profile{}, err
	}
	if requested = strings.TrimSpace(requested); requested != "" {
		for _, profile := range live {
			if profile.ID == requested {
				return profile, nil
			}
		}
		for _, profile := range live {
			if strings.EqualFold(profile.Name, requested) {
				return profile, nil
			}
		}
	}
	if requested == "" && len(live) == 1 {
		return live[0], nil
	}
	choices := make([]string, 0, len(live))
	for _, profile := range live {
		choices = append(choices, fmt.Sprintf("%q (%s)", profile.Name, profile.ID))
	}
	return profiles.Profile{}, protocol.Refuse(protocol.RefusalInvalidInput, "choose --profile <name|id>; available profiles: %s", strings.Join(choices, ", "))
}

func (d *Daemon) requireSeedInProfile(id, profileID string, archive bool) error {
	seed, _, err := d.readSeed(id)
	if err != nil {
		return err
	}
	if seed.ProfileID == profileID {
		return nil
	}
	owner, err := d.store.GetProfile(seed.ProfileID)
	if err != nil {
		return err
	}
	if archive && owner.Deleted() && garden.Closed(seed.Status) {
		return nil
	}
	caller, err := d.store.GetProfile(profileID)
	if err != nil {
		return err
	}
	return seedElsewhere{seedID: seed.ID, error: protocol.Refuse(protocol.RefusalNotFound, "seed %s belongs to profile %q (%s); caller belongs to profile %q (%s)", id, owner.Name, owner.ID, caller.Name, caller.ID)}
}

type seedElsewhere struct {
	error
	seedID string
}

func (e seedElsewhere) Unwrap() error { return e.error }

func hidingOtherProfiles(by who.Actor, err error) error {
	var elsewhere seedElsewhere
	if _, client := by.Client(); client && errors.As(err, &elsewhere) {
		return noSuchSeed(elsewhere.seedID)
	}
	return err
}

func (d *Daemon) scopeGardenRequest(cmd string, msg any, selected string) error {
	return d.scopeGardenRequestWithArchive(cmd, msg, selected, true)
}

func (d *Daemon) scopeGardenRequestWithArchive(cmd string, msg any, selected string, allowArchive bool) error {
	if !strings.HasPrefix(cmd, "seed_") {
		return nil
	}
	raw, err := json.Marshal(msg)
	if err != nil {
		return err
	}
	var scope struct {
		SourceSessionID protocol.SessionID `json:"source_session_id"`
		ProfileID       string             `json:"profile_id"`
		SeedID          string             `json:"seed_id"`
		ToSeedID        string             `json:"to_seed_id"`
		PartOf          string             `json:"part_of"`
		DiscoveredFrom  string             `json:"discovered_from"`
		Plot            string             `json:"plot"`
		Member          string             `json:"member"`
	}
	if err := json.Unmarshal(raw, &scope); err != nil {
		return err
	}
	if selected != "" && strings.TrimSpace(scope.ProfileID) != "" {
		chosen, err := d.resolveGardenProfile("", scope.ProfileID, "")
		if err != nil {
			return err
		}
		if chosen.ID != selected {
			owner, err := d.store.GetProfile(selected)
			if err != nil {
				return err
			}
			return protocol.Refuse(protocol.RefusalInvalidInput, "request names profile %q; app belongs to profile %q", chosen.Name, owner.Name)
		}
	}
	profile, err := d.resolveGardenProfile(scope.SourceSessionID, scope.ProfileID, selected)
	if err != nil {
		return err
	}
	if selected != "" && profile.ID != selected {
		owner, err := d.store.GetProfile(selected)
		if err != nil {
			return err
		}
		return protocol.Refuse(protocol.RefusalInvalidInput, "source session belongs to profile %q; app belongs to profile %q", profile.Name, owner.Name)
	}
	archive := allowArchive && (cmd == cmdSeedShow || cmd == cmdSeedNotes || cmd == protocol.CmdSeedDocumentGet)
	resolved := map[string]string{"profile_id": profile.ID}
	for _, ref := range []struct {
		field string
		id    *string
	}{
		{"seed_id", &scope.SeedID}, {"to_seed_id", &scope.ToSeedID}, {"part_of", &scope.PartOf},
		{"discovered_from", &scope.DiscoveredFrom}, {"plot", &scope.Plot},
	} {
		if *ref.id == "" {
			continue
		}
		id, err := d.resolveSeedRef(*ref.id, profile.ID)
		if err != nil {
			return err
		}
		if err := d.requireSeedInProfile(id, profile.ID, archive); err != nil {
			return err
		}
		*ref.id = id
		resolved[ref.field] = id
	}
	if scope.Member != "" {
		member, found, err := d.crewMemberIn(profile.ID, scope.Member)
		if err != nil {
			return err
		}
		if !found {
			member, found = d.crewMemberKeyed(scope.Member)
		}
		if found {
			resolved["member"] = member.ID
		}
	}
	rewritten, err := json.Marshal(resolved)
	if err != nil {
		return err
	}
	return json.Unmarshal(rewritten, msg)
}

func (d *Daemon) resolveSeedRef(ref, profileID string) (string, error) {
	ref = strings.TrimSpace(ref)
	if garden.ValidateID(ref) == nil {
		return ref, nil
	}
	read, _, err := d.runDocQuery(docstore.Query{
		Namespace:  garden.Namespace,
		Collection: garden.CollectionSeeds,
		Filters:    append(gardenProfileFilters(profileID), docstore.Filter{Field: "step_slug", Op: docstore.OpEq, Value: ref}),
		Sort:       &docstore.Sort{Field: docstore.FieldCreatedAt, Desc: true},
		Limit:      docstore.MaxLimit,
	})
	if err != nil {
		return "", err
	}
	switch len(read.Documents) {
	case 0:
		return "", protocol.Refuse(protocol.RefusalNotFound, "%q is neither a seed id nor the slug of a seed in this profile: a seed id is %q followed by 6 characters, like s-7k3f9m; `{attn seed search <words>}` finds a seed by what it says", ref, "s-")
	case 1:
		return read.Documents[0].ID, nil
	}
	var matches strings.Builder
	for _, doc := range read.Documents {
		seed, err := garden.Decode(doc.Body)
		if err != nil {
			return "", err
		}
		fmt.Fprintf(&matches, "\n  %s  %s  %s", seed.ID, seed.Status, seed.Title)
	}
	return "", protocol.Refuse(protocol.RefusalInvalidInput, "the slug %s names %d seeds in this profile, so name one by its id:%s", ref, len(read.Documents), matches.String())
}

func gardenProfileFilters(profileID string) []docstore.Filter {
	if profileID == "" {
		return nil
	}
	return []docstore.Filter{{Field: "profile_id", Op: docstore.OpEq, Value: profileID}}
}

func (d *Daemon) seedBirthProfile(seed garden.Seed) (string, error) {
	if seed.ProfileID != "" {
		return seed.ProfileID, nil
	}
	var sessionID protocol.SessionID
	if planter, ok := seed.Planter.Party(); ok {
		sessionID, _ = planter.Session()
	}
	if sessionID == "" {
		sessionID, _ = seed.Tender.Session()
	}
	profile, err := d.resolveGardenProfile(sessionID, "", "")
	if err != nil {
		return "", err
	}
	return profile.ID, nil
}

func firstProfile(ids []string) string {
	if len(ids) == 0 {
		return ""
	}
	return ids[0]
}

func (d *Daemon) sendGardenScopeError(client *wsClient, cmd string, msg any, err error) {
	raw, _ := json.Marshal(msg)
	var request struct {
		RequestID string `json:"request_id"`
	}
	_ = json.Unmarshal(raw, &request)
	event := cmd + "_result"
	d.sendToClient(client, map[string]any{"event": event, "profile_id": client.selectedProfile(), "request_id": request.RequestID, "success": false, "error": err.Error()})
}
