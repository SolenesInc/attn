package daemon

import (
	"fmt"
	"os"
	"strings"

	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

func (d *Daemon) createCrewMember(profileID, name, agent string, kind protocol.SessionKind) (crew.Member, error) {
	name = strings.TrimSpace(name)
	if err := crew.ValidateName(name); err != nil {
		return crew.Member{}, err
	}
	if harnessID(agent) == "" {
		return crew.Member{}, fmt.Errorf("a member needs a harness: pass --agent, %s", d.harnessChoices())
	}
	if err := d.validateCrewLaunchSelection(crew.Member{ProfileID: profileID, Agent: agent, Kind: kind}, false); err != nil {
		return crew.Member{}, err
	}
	identities, err := d.store.CrewIdentities()
	if err != nil {
		return crew.Member{}, err
	}
	for _, held := range identities {
		if held.ProfileID != profileID || !strings.EqualFold(held.Name, name) {
			continue
		}
		if held.Retired {
			return crew.Member{}, protocol.Refuse(protocol.RefusalConflict, "%s is retired: restore them with {attn crew restore %s}, or pick another name", held.Name, held.Name)
		}
		profile, err := d.store.GetProfile(profileID)
		if err != nil {
			return crew.Member{}, err
		}
		return crew.Member{}, fmt.Errorf("%s already exists in profile %q", held.Name, profile.Name)
	}
	key := d.unusedCrewKey(name, identities)
	home, err := d.newCrewHome(profileID, name)
	if err != nil {
		return crew.Member{}, err
	}
	member := crew.Member{ID: key, Name: name, ProfileID: profileID, Home: home, Agent: harnessID(agent), Kind: kind, AwarenessDirs: []string{}}
	created := false
	defer func() {
		if !created {
			_ = os.RemoveAll(member.HomeDir(d.dataRoot))
		}
	}()
	if err := d.requireCrewFiles(member); err != nil {
		return crew.Member{}, err
	}
	schema, err := d.crewCollection()
	if err != nil {
		return crew.Member{}, err
	}
	if err := d.profileStore(profileID).CreateCrewMember(store.CrewIdentity{Key: key, ProfileID: profileID, Name: name}); err != nil {
		return crew.Member{}, err
	}
	if _, err := d.writeCrewMember(*schema, member, docstore.ExpectAbsent, busFact(FactCrewRegistered, key)); err != nil {
		if undo := d.store.DeleteCrewMember(key); undo != nil {
			d.logf("crew: removing %s's identity after its record failed: %v", key, undo)
		}
		return crew.Member{}, err
	}
	created = true
	d.publishArrangementChanged(profileID)
	d.logf("crew: created %s (key %s) in profile %s at %s", name, key, profileID, member.HomeDir(d.dataRoot))
	return member, nil
}
