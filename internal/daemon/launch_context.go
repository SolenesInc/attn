package daemon

import (
	"strings"

	"github.com/victorarias/attn/internal/hooks"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

func (d *Daemon) prepareLaunchContext(sessionID protocol.SessionID, selfReportPullRequests, agentTools bool) (hooks.Launch, []string, error) {
	vents := d.launchVentIntent(sessionID)
	gardenV2 := d.on(setting.GardenV2Enabled)
	launch := hooks.Launch{
		Garden:                 true,
		GardenV2:               gardenV2,
		Asks:                   d.launchedWithAsks(sessionID),
		Vent:                   vents.Vent,
		ToolVents:              vents.ToolVents,
		Views:                  d.on(setting.ViewsEnabled),
		Modules:                d.on(setting.ModulesEnabled),
		Surfaces:               d.on(setting.SurfacesEnabled),
		Artifacts:              d.on(setting.ArtifactsEnabled),
		SelfReportPullRequests: selfReportPullRequests,
	}
	if d.store != nil {
		_, kind, _ := d.store.SessionLifetime(sessionID)
		launch.Chat = kind == protocol.SessionKindChat
	}
	if gardenV2 && d.store != nil {
		if profileID, err := d.store.SessionProfileID(sessionID); err == nil && profileID != "" {
			if beds, _, _, err := d.bedsInProfile(profileID); err == nil && len(beds) > 0 {
				names := make([]string, len(beds))
				for i, bed := range beds {
					names[i] = bed.Name
				}
				launch.GardenBeds = strings.Join(names, ", ")
			}
		}
	}
	member, block, _, err := d.crewPrimeForSession(sessionID, agentTools)
	if err != nil {
		d.logf("crew: refusing launch priming for session %s: %v", sessionID, err)
		return launch, nil, err
	}
	launch.Crew = block
	if b, ok := d.botOfSession(sessionID); ok {
		launch.Bot = hooks.LaunchBot{Name: b.Name, Folder: d.botFolder(b), Instructions: b.Instructions, Cleared: b.InstructionsVersion > 0 && strings.TrimSpace(b.Instructions) == ""}
	}
	return launch, member.AwarenessDirs, nil
}
