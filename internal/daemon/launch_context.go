package daemon

import (
	"crypto/sha256"
	"encoding/binary"
	"fmt"
	"strconv"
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

func (d *Daemon) instructionsVersion(sessionID protocol.SessionID) int {
	h := sha256.New()
	writeField := func(k, v string) {
		fmt.Fprintf(h, "%s=%d:%s\n", k, len(v), v)
	}
	gardenV2 := d.on(setting.GardenV2Enabled)
	writeField("garden_v2", strconv.FormatBool(gardenV2))
	if d.store != nil {
		vents := d.launchVentIntent(sessionID)
		writeField("asks", strconv.FormatBool(d.launchedWithAsks(sessionID)))
		writeField("vent", strconv.FormatBool(vents.Vent))
		writeField("tool_vents", strconv.FormatBool(vents.ToolVents))
	} else {
		writeField("asks", strconv.FormatBool(d.asksSettingOn()))
		vent := d.analyticsEnabled()
		writeField("vent", strconv.FormatBool(vent))
		writeField("tool_vents", strconv.FormatBool(vent && d.toolVentsEnabled()))
	}
	writeField("views", strconv.FormatBool(d.on(setting.ViewsEnabled)))
	writeField("modules", strconv.FormatBool(d.on(setting.ModulesEnabled)))
	writeField("surfaces", strconv.FormatBool(d.on(setting.SurfacesEnabled)))
	writeField("artifacts", strconv.FormatBool(d.on(setting.ArtifactsEnabled)))
	if gardenV2 && d.store != nil {
		if profileID, err := d.store.SessionProfileID(sessionID); err == nil && profileID != "" {
			if beds, _, _, err := d.bedsInProfile(profileID); err == nil && len(beds) > 0 {
				names := make([]string, len(beds))
				for i, bed := range beds {
					names[i] = bed.Name
				}
				writeField("garden_beds", strings.Join(names, ", "))
			}
		}
	}
	if member, bound := d.crewMemberForSession(sessionID); bound {
		writeField("crew.id", member.ID)
		writeField("crew.name", member.Name)
		writeField("crew.home", member.Home)
		writeField("crew.cwd", strings.TrimSpace(member.CWD))
		for i, dir := range member.AwarenessDirs {
			writeField("crew.awareness."+strconv.Itoa(i), dir)
		}
		writeField("crew.chief", strconv.FormatBool(member.Chief))
		if member.Chief {
			if root, err := d.notebookRoot(member.ProfileID); err == nil {
				writeField("crew.notebook_root", root)
			}
			if member.FirstDay != nil {
				writeField("crew.previous_chief", string(member.FirstDay.PreviousChief))
			}
			if onboarding, ok := member.PendingOnboarding(); ok {
				writeField("crew.onboarding", string(onboarding))
			}
		}
		writeField("crew.charter", d.crewCharterText(member))
	}
	if b, ok := d.botOfSession(sessionID); ok {
		writeField("bot.id", b.ID)
		writeField("bot.name", b.Name)
		writeField("bot.folder", d.botFolder(b))
		writeField("bot.instructions_version", strconv.Itoa(b.InstructionsVersion))
		writeField("bot.instructions", b.Instructions)
		writeField("bot.cleared", strconv.FormatBool(b.InstructionsVersion > 0 && strings.TrimSpace(b.Instructions) == ""))
	}
	sum := h.Sum(nil)
	v := int(binary.BigEndian.Uint64(sum[:8]) & 0x7fffffff)
	if v == 0 {
		v = 1
	}
	return v
}

func instructionSettingKey(key string) bool {
	switch key {
	case setting.GardenV2Enabled.Key,
		setting.ViewsEnabled.Key,
		setting.ModulesEnabled.Key,
		setting.SurfacesEnabled.Key,
		setting.ArtifactsEnabled.Key,
		setting.AsksEnabled.Key,
		setting.AnalyticsEnabled.Key,
		setting.AnalyticsToolVents.Key,
		setting.NotebookRoot.Key:
		return true
	}
	return false
}
