package daemon

import (
	"crypto/sha256"
	"encoding/binary"
	"fmt"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/bot"
	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/hooks"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

type instructionSnapshot struct {
	gardenV2            bool
	asks                bool
	vent                bool
	toolVents           bool
	settings            []string
	gardenBeds          string
	member              crew.Member
	crewBound           bool
	crewNotebookRoot    string
	hasCrewNotebookRoot bool
	crewCharter         string
	bot                 bot.Bot
	hasBot              bool
	botFolder           string
	botChatShows        string
}

func (d *Daemon) baseInstructionSnapshot(sessionID protocol.SessionID) instructionSnapshot {
	snap := instructionSnapshot{
		gardenV2: d.on(setting.GardenV2Enabled),
		settings: d.hintSettingsOn(),
	}
	if d.store != nil {
		vents := d.launchVentIntent(sessionID)
		snap.asks = d.launchedWithAsks(sessionID)
		snap.vent = vents.Vent
		snap.toolVents = vents.ToolVents
	} else {
		snap.asks = d.asksSettingOn()
		snap.vent = d.analyticsEnabled()
		snap.toolVents = snap.vent && d.toolVentsEnabled()
	}
	if snap.gardenV2 && d.store != nil {
		if profileID, err := d.store.SessionProfileID(sessionID); err == nil && profileID != "" {
			if beds, _, _, err := d.bedsInProfile(profileID); err == nil && len(beds) > 0 {
				names := make([]string, len(beds))
				for i, bed := range beds {
					names[i] = bed.Name
				}
				snap.gardenBeds = strings.Join(names, ", ")
			}
		}
	}
	return snap
}

func (d *Daemon) hintSettingsOn() []string {
	return slices.DeleteFunc(prompts.HintSettings(), func(key string) bool {
		s, known := setting.Lookup(key)
		return !known || !d.on(s)
	})
}

func (d *Daemon) hashInstructions(snap instructionSnapshot) int {
	h := sha256.New()
	writeField := func(k, v string) {
		fmt.Fprintf(h, "%s=%d:%s\n", k, len(v), v)
	}
	writeField("garden_v2", strconv.FormatBool(snap.gardenV2))
	writeField("asks", strconv.FormatBool(snap.asks))
	writeField("vent", strconv.FormatBool(snap.vent))
	writeField("tool_vents", strconv.FormatBool(snap.toolVents))
	writeField("modules", strconv.FormatBool(slices.Contains(snap.settings, setting.ModulesEnabled.Key)))
	writeField("surfaces", strconv.FormatBool(slices.Contains(snap.settings, setting.SurfacesEnabled.Key)))
	writeField("artifacts", strconv.FormatBool(slices.Contains(snap.settings, setting.ArtifactsEnabled.Key)))
	for _, key := range snap.settings {
		switch key {
		case setting.ModulesEnabled.Key, setting.SurfacesEnabled.Key, setting.ArtifactsEnabled.Key:
		default:
			writeField(key, "true")
		}
	}
	if snap.gardenBeds != "" {
		writeField("garden_beds", snap.gardenBeds)
	}
	if snap.crewBound {
		member := snap.member
		writeField("crew.id", member.ID)
		writeField("crew.name", member.Name)
		writeField("crew.home", member.Home)
		writeField("crew.cwd", strings.TrimSpace(member.CWD))
		for i, dir := range member.AwarenessDirs {
			writeField("crew.awareness."+strconv.Itoa(i), dir)
		}
		writeField("crew.chief", strconv.FormatBool(member.Chief))
		if member.Chief {
			if snap.hasCrewNotebookRoot {
				writeField("crew.notebook_root", snap.crewNotebookRoot)
			}
			if member.FirstDay != nil {
				writeField("crew.previous_chief", string(member.FirstDay.PreviousChief))
			}
			if onboarding, ok := member.PendingOnboarding(); ok {
				writeField("crew.onboarding", string(onboarding))
			}
		}
		writeField("crew.charter", snap.crewCharter)
	}
	if snap.hasBot {
		b := snap.bot
		writeField("bot.id", b.ID)
		writeField("bot.name", b.Name)
		writeField("bot.folder", snap.botFolder)
		writeField("bot.instructions_version", strconv.Itoa(b.InstructionsVersion))
		writeField("bot.instructions", b.Instructions)
		writeField("bot.cleared", strconv.FormatBool(b.InstructionsVersion > 0 && strings.TrimSpace(b.Instructions) == ""))
	}
	if snap.botChatShows != "" {
		writeField("bot_chat_shows", snap.botChatShows)
	}
	sum := h.Sum(nil)
	v := int(binary.BigEndian.Uint64(sum[:8]) & 0x7fffffff)
	if v == 0 {
		v = 1
	}
	return v
}

func (d *Daemon) prepareLaunchContext(sessionID protocol.SessionID, selfReportPullRequests, agentTools bool) (hooks.Launch, []string, error) {
	launch, dirs, _, err := d.prepareLaunchContextWithVersion(sessionID, selfReportPullRequests, agentTools, "")
	return launch, dirs, err
}

func (d *Daemon) prepareLaunchContextWithVersion(sessionID protocol.SessionID, selfReportPullRequests, agentTools bool, shows string) (hooks.Launch, []string, int, error) {
	snap := d.baseInstructionSnapshot(sessionID)
	snap.botChatShows = shows
	launch := hooks.Launch{
		Garden:                 true,
		GardenV2:               snap.gardenV2,
		Asks:                   snap.asks,
		Vent:                   snap.vent,
		ToolVents:              snap.toolVents,
		Settings:               snap.settings,
		SelfReportPullRequests: selfReportPullRequests,
		GardenBeds:             snap.gardenBeds,
	}
	if d.store != nil {
		_, kind, _ := d.store.SessionLifetime(sessionID)
		launch.Chat = kind == protocol.SessionKindChat
	}
	member, priming, block, bound, err := d.crewPrimeForSession(sessionID, agentTools)
	if err != nil {
		d.logf("crew: refusing launch priming for session %s: %v", sessionID, err)
		return launch, nil, 0, err
	}
	snap.member, snap.crewBound = member, bound
	if bound {
		snap.crewCharter = priming.Charter
		if member.Chief {
			snap.crewNotebookRoot, snap.hasCrewNotebookRoot = priming.NotebookRoot, true
		}
	}
	launch.Crew = block
	if b, ok := d.botRunning(sessionID); ok {
		folder := d.botFolder(b)
		snap.bot, snap.hasBot, snap.botFolder = b, true, folder
		_, inBotChat := d.botOfSession(sessionID)
		launch.Bot = hooks.LaunchBot{ID: b.ID, Name: b.Name, Folder: folder, Instructions: b.Instructions, Cleared: b.InstructionsVersion > 0 && strings.TrimSpace(b.Instructions) == "", InBotChat: inBotChat, Shows: shows}
	}
	return launch, member.AwarenessDirs, d.hashInstructions(snap), nil
}

// botChatShows is bot_chat_shows for a bot's own chat, and empty for every other session.
func (d *Daemon) botChatShows(sessionID protocol.SessionID) string {
	if _, ok := d.botOfSession(sessionID); !ok {
		return ""
	}
	return d.setting(setting.BotChatShows)
}

func (d *Daemon) instructionsVersion(sessionID protocol.SessionID, shows string) int {
	snap := d.baseInstructionSnapshot(sessionID)
	snap.botChatShows = shows
	snap.member, snap.crewBound = d.crewMemberForSession(sessionID)
	if snap.crewBound {
		snap.crewCharter = d.crewCharterText(snap.member)
		if snap.member.Chief {
			if root, err := d.notebookRoot(snap.member.ProfileID); err == nil {
				snap.crewNotebookRoot, snap.hasCrewNotebookRoot = root, true
			}
		}
	}
	if b, ok := d.botRunning(sessionID); ok {
		snap.bot, snap.hasBot, snap.botFolder = b, true, d.botFolder(b)
	}
	return d.hashInstructions(snap)
}

func instructionSettingKey(key string) bool {
	switch key {
	case setting.GardenV2Enabled.Key,
		setting.AsksEnabled.Key,
		setting.AnalyticsEnabled.Key,
		setting.AnalyticsToolVents.Key,
		setting.NotebookRoot.Key,
		setting.BotChatShows.Key:
		return true
	}
	return slices.Contains(prompts.HintSettings(), key)
}
