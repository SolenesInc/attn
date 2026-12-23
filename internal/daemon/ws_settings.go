package daemon

import (
	"context"
	"encoding/json"
	"fmt"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/headless"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

func (d *Daemon) handleGetSettingsWS(client *wsClient, msg *protocol.GetSettingsMessage) {
	if machine := protocol.Deref(msg.Machine); machine != "" {
		result := protocol.SettingsReadResultMessage{Event: protocol.EventSettingsReadResult, RequestID: protocol.Deref(msg.RequestID), Machine: machine}
		settings, err := Call[protocol.SettingsListResult](d.life.Context(), d.router(), *msg)
		if err != nil {
			result.Error = protocol.Ptr(err.Error())
		} else {
			result.Settings, result.Success = &settings, true
		}
		d.sendToClient(client, result)
		return
	}
	d.logf("Getting settings")
	profileID := client.selectedProfile()
	d.sendToClient(client, &protocol.SettingsUpdatedMessage{
		Event:     protocol.EventSettingsUpdated,
		RequestID: msg.RequestID,
		Settings:  d.settingsSnapshot(profileID),
		ProfileID: protocol.Ptr(profileID),
	})
	d.sendToClient(client, d.harnessCatalogMessage())
}

func (d *Daemon) registerSettingCommands(commands *commandRegistry) {
	onApp(commands, protocol.CmdGetSettings, func(client *wsClient, msg *protocol.GetSettingsMessage) way {
		if protocol.Deref(msg.Machine) != "" {
			return besideClient(client, msg)
		}
		return holdsClient(client, msg)
	}, refusedInRecovery, d.handleGetSettingsWS)
	onApp(commands, protocol.CmdBusStatusGet, besideClient, servedInRecovery, d.handleBusStatusGet).quiet()
	onApp(commands, protocol.CmdSetSetting, holdsClient, refusedInRecovery, d.handleSetSettingWS)
	onApp(commands, protocol.CmdBusSetConsumerEnabled, holdsClient, servedInRecovery, d.handleBusSetConsumerEnabled)
}

func (d *Daemon) handleSetSettingWS(client *wsClient, msg *protocol.SetSettingMessage) {
	spec, known := lookupSetting(msg.Key)
	if known {
		d.logf("Setting %s = %s", msg.Key, spec.Shown(msg.Value))
	} else {
		d.logf("Setting unknown %s", msg.Key)
	}
	selected := client.selectedProfile()
	if known && spec.Scope == setting.PerProfile && protocol.Deref(msg.ProfileID) == "" {
		msg.ProfileID = protocol.Ptr(selected)
	}
	entry, err := d.setSetting(d.life.Context(), msg)
	response := &protocol.SettingsUpdatedMessage{Event: protocol.EventSettingsUpdated, RequestID: msg.RequestID, ChangedKey: protocol.Ptr(msg.Key), Success: protocol.Ptr(err == nil)}
	if entry != nil {
		response.Notice = entry.Notice
	}
	if err != nil {
		d.logf("Setting validation failed: %v", err)
		response.Error = protocol.Ptr(err.Error())
		response.Settings = d.settingsSnapshot(selected)
		response.ProfileID = protocol.Ptr(selected)
	}
	if err != nil || msg.RequestID != nil {
		d.sendToClient(client, response)
	}
}

func (d *Daemon) readSettings(_ context.Context, msg protocol.GetSettingsMessage) (protocol.SettingsListResult, error) {
	list, entry, err := d.settingsList(&msg)
	switch {
	case err != nil:
		return protocol.SettingsListResult{}, err
	case entry != nil:
		return protocol.SettingsListResult{Entries: []protocol.SettingEntry{*entry}}, nil
	}
	return *list, nil
}

func (d *Daemon) setSetting(ctx context.Context, msg *protocol.SetSettingMessage) (*protocol.SettingEntry, error) {
	entry, err := Call[*protocol.SettingEntry](ctx, d.router(), *msg)
	if err == nil && msg.Key == setting.ProjectsDirectory.Key {
		d.learnProjectsDirectorySet(protocol.Deref(msg.Machine), msg.Value)
	}
	return entry, err
}

func (d *Daemon) learnProjectsDirectorySet(machine, folder string) {
	host := d.machineFor(machine).Outpost()
	if host == "" {
		return
	}
	if err := d.store.SetOutpostProjectsDirectory(host, folder, busFact(FactOutpostChanged, host)); err != nil {
		d.logf("outpost %s projects directory: %v", host, err)
		return
	}
	d.announceCommitted()
}

func (d *Daemon) applySetting(_ context.Context, msg protocol.SetSettingMessage) (*protocol.SettingEntry, error) {
	spec, err := writableSetting(msg.Key)
	if err != nil {
		return nil, err
	}
	if err := validateSetting(d, spec, msg.Key, msg.Value); err != nil {
		return nil, err
	}
	if err := d.refuseNestedNotebookSetting(msg); err != nil {
		return nil, err
	}
	var notice string
	if spec == setting.AttnStackEnabled {
		if notice, err = d.syncAttnStack(setting.ParseBool(msg.Value)); err != nil {
			return nil, err
		}
	}
	if spec.Scope == setting.PerProfile {
		return d.applyProfileSetting(spec, msg)
	}
	if spec.Kind == setting.Bool && strings.TrimSpace(msg.Value) != "" {
		msg.Value = strconv.FormatBool(setting.ParseBool(msg.Value))
	}
	turnsAnalyticsOn := spec == setting.AnalyticsEnabled && setting.ParseBool(msg.Value)
	if turnsAnalyticsOn {
		if err := d.startAnalytics(); err != nil {
			return nil, err
		}
	}
	if spec.Kind == setting.Secret {
		return d.applySecret(spec, msg.Value)
	}
	if err := d.store.SetSettingChecked(d.storedSettingKey(msg.Key), msg.Value, busFact(FactSettingChanged, msg.Key)); err != nil {
		if turnsAnalyticsOn {
			d.configureAnalytics()
		}
		return nil, err
	}
	pausepoint.At(pausepoint.SettingCommitted)
	d.applySettingChange(msg.Key, msg.Value, true)

	entry := d.settingEntry(spec, msg.Key, d.settingValue(spec, msg.Key, nil, ""))
	if notice != "" {
		entry.Notice = &notice
	}
	return &entry, nil
}

func (d *Daemon) secret(ctx context.Context, s *setting.Setting) (string, error) {
	kept, err := Call[protocol.SecretValue](ctx, d.router(), protocol.ReadSecretMessage{Cmd: protocol.CmdReadSecret, Key: s.Key})
	return kept.Value, err
}

func (d *Daemon) readSecret(_ context.Context, msg protocol.ReadSecretMessage) (protocol.SecretValue, error) {
	if spec, known := setting.Lookup(msg.Key); !known || spec.Kind != setting.Secret {
		return protocol.SecretValue{}, fmt.Errorf("%s is no secret setting", msg.Key)
	}
	value, err := d.store.Secret(msg.Key)
	return protocol.SecretValue{Value: value}, err
}

func (d *Daemon) applySecret(spec *setting.Setting, value string) (*protocol.SettingEntry, error) {
	shown, err := d.store.SetSecret(spec.Key, value)
	if err != nil {
		return nil, err
	}
	d.settingChanged(spec.Key, shown)
	entry := d.settingEntry(spec, spec.Key, shown)
	return &entry, nil
}

func (d *Daemon) applyProfileSetting(spec *setting.Setting, msg protocol.SetSettingMessage) (*protocol.SettingEntry, error) {
	profile, err := d.settingsProfile(msg.SourceSessionID, msg.ProfileID)
	if err != nil {
		return nil, err
	}
	fact := busFact(FactSettingChanged, msg.Key)
	if err := d.profileStore(profile.ID).SetSetting(msg.Key, strings.TrimSpace(msg.Value), fact); err != nil {
		return nil, err
	}
	if msg.Key == setting.NotebookRoot.Key {
		d.notebookFoldersChanged()
	}
	d.announceCommitted()
	entry := d.settingEntry(spec, msg.Key, d.settingValue(spec, msg.Key, nil, profile.ID))
	return &entry, nil
}

func (d *Daemon) settingChanged(key, value string) {
	d.applySettingChange(key, value, false)
}

func (d *Daemon) applySettingChange(key, value string, committed bool) {
	if key == setting.ModulesEnabled.Key {
		if setting.ParseBool(value) {
			d.modulesTurnedOn()
		} else {
			d.modulesTurnedOff()
		}
		d.homeDesktopsListingChanged()
	}
	if key == setting.SurfacesEnabled.Key {
		on := setting.ParseBool(value)
		d.syncSurfaceModules(on)
		d.restartSurfacePrograms()
		d.surfacesSettingChanged(on)
		d.homeDesktopsListingChanged()
	}
	if key == setting.BotsEnabled.Key || key == setting.ChatAgentsEnabled.Key {
		d.builtInModuleChanged("bots")
	}
	if spec, ok := setting.Lookup(key); ok && spec.Stage != setting.NotAFeature && spec.Group == setting.Agents {
		d.ensurePluginSkills()
	}
	if harness, ok := isAgentExecutableSettingKey(key); ok {
		d.invalidateHarnessModels(harness)
		d.ensureAvailableAgentSkills()
	}
	if isSessionCostPriceSetting(key) {
		d.publishSessionCostReprices()
	}
	if key == setting.AnalyticsEnabled.Key {
		d.configureAnalytics()
		if d.home.Active() && !d.analyticsEnabled() {
			if err := d.endOutpostAnalyticsGeneration(); err != nil {
				d.logf("analytics: tell outposts to drop what they recorded: %v", err)
			}
		}
	}
	if key == setting.AnalyticsSubjectSecret.Key {
		d.analyticsSecretChanged()
	}
	if key == setting.PhoneAccessEnabled.Key {
		d.configurePhoneAccess()
	}
	if key == setting.PhoneHoldAtComputer.Key || key == setting.ActivityPresenceIdleSeconds.Key {
		d.phoneHoldChanged()
	}
	if key == setting.BroutListen.Key || key == setting.BroutConfig.Key {
		d.configureBroutEndpoint()
	}
	if key == setting.AnalyticsEnabled.Key || key == setting.AnalyticsSharingEnabled.Key {
		if !d.analyticsSharing() {
			d.home.analyticsUpload.withdraw()
		}
		d.queueAnalyticsShip()
	}
	if key == setting.HeadlessContextWindowCap.Key {
		d.applyHeadlessContextWindowCap()
	}
	if key == setting.HeadlessTasksEnabled.Key {
		d.applyHeadlessTasksMode()
	}
	if key == setting.HeadlessTasksEnabled.Key || key == setting.ModelCallsAgent.Key || key == setting.NewSessionAgent.Key {
		d.checkModelCallSpare()
	}
	if monitorPolicySetting(key) {
		d.pushMonitorPolicies()
	}
	if key == setting.AutoSettleEnabled.Key {
		if setting.ParseBool(value) {
			d.armAutoSettleForRunningSessions()
		} else {
			d.cancelAllAutoSettle()
		}
	}
	if key == setting.ActivityEnabled.Key && !setting.ParseBool(value) {
		d.clearAllSessionActivity()
	}
	if key == setting.AttentionSupervisor.Key {
		d.attentionSupervisorSettingChanged(setting.ParseBool(value))
	}
	if spec, ok := setting.Lookup(key); ok && spec == setting.CodeNavDefinition {
		d.life.Go("codeNavDefinitionChanged", func() { d.reportTileDocuments(d.tileDocuments.bumpAll()) })
	}
	if committed {
		d.announceCommitted()
	} else {
		d.publishFact(FactSettingChanged, key, nil)
	}
	for _, a := range d.adapters() {
		a.SettingChanged(key)
	}
}

func (d *Daemon) refreshChangedSettings(before map[string]string, restated ...string) {
	after := d.settingValues()
	for key := range before {
		if _, ok := after[key]; !ok {
			after[key] = ""
		}
	}
	if attnStack := setting.AttnStackEnabled.Key; before[attnStack] != after[attnStack] || slices.Contains(restated, attnStack) {
		d.followAttnStackSetting()
	}
	for key, value := range after {
		if before[key] == value {
			continue
		}
		d.settingChanged(key, value)
	}
}

func (d *Daemon) projectSettingsUpdated(changedKey string) {
	d.projectSnapshot(snapshotSettings+":"+changedKey, func() {
		base := d.daemonSettingsSnapshot()
		const unscopedKey = "\x00unscoped"
		d.wsHub.PublishPerScope(func(client *wsClient) string {
			if profileID := client.selectedProfile(); profileID != "" {
				return profileID
			}
			return unscopedKey
		}, func(scope string) (any, bool) {
			profileID := scope
			if profileID == unscopedKey {
				profileID = ""
			}
			event := &protocol.SettingsUpdatedMessage{
				Event:     protocol.EventSettingsUpdated,
				Settings:  d.withProfileSettings(base, profileID),
				ProfileID: protocol.Ptr(profileID),
			}
			if strings.TrimSpace(changedKey) != "" {
				event.ChangedKey = protocol.Ptr(d.wireSettingKey(changedKey))
			}
			return event, true
		})
	})
}

func (d *Daemon) settingsSnapshot(profileID string) map[string]interface{} {
	return d.withProfileSettings(d.daemonSettingsSnapshot(), profileID)
}

func (d *Daemon) withProfileSettings(base map[string]interface{}, profileID string) map[string]interface{} {
	settings := make(map[string]interface{}, len(base)+2)
	for k, v := range base {
		settings[k] = v
	}
	if own := d.profileNotebookRoot(profileID); own != "" {
		settings[setting.NotebookRoot.Key] = own
	}
	settings[setting.PullRequestOwnComments.Key] = string(d.pullRequestOwnComments(profileID))
	settings[setting.GardenTenderResume.Key] = map[bool]string{true: "on", false: "off"}[d.tenderResumeOn(profileID)]
	settings[setting.SidebarScreen.Key] = d.store.ProfileSetting(profileID, setting.SidebarScreen.Key)
	settings[setting.FileOpeners.Key] = d.store.ProfileSetting(profileID, setting.FileOpeners.Key)
	settings[setting.ModuleKeys.Key] = d.store.ProfileSetting(profileID, setting.ModuleKeys.Key)
	settings[setting.BrowserFavorites.Key] = d.store.ProfileSetting(profileID, setting.BrowserFavorites.Key)
	settings[setting.FileOpenersEffective.Key] = d.fileOpenersSetting(profileID)
	rules := d.phonePushRules(profileID)
	settings[setting.PhonePushRoles.Key] = rules.rolesValue()
	settings[setting.PhonePushAsksAlways.Key] = map[bool]string{true: "on", false: "off"}[rules.asksAlways]
	if root, err := d.notebookRoot(profileID); err == nil {
		settings[setting.NotebookRootEffective.Key] = root
	}
	return settings
}

func executableSetting(agent string, kind harness.Kind) *setting.Setting {
	family := setting.TerminalExecutable
	if kind == harness.Chat {
		family = setting.ChatExecutable
	}
	return family.For(strings.TrimSpace(strings.ToLower(agent)))
}

func isAgentExecutableSettingKey(key string) (agent string, ok bool) {
	lower := strings.TrimSpace(strings.ToLower(key))
	for _, kind := range []harness.Kind{harness.Terminal, harness.Chat} {
		if agent, found := strings.CutSuffix(lower, "_"+string(kind)+"_executable"); found && normalizePluginAgent(agent) != "" {
			return agent, true
		}
	}
	return "", false
}

func (d *Daemon) daemonSettingsSnapshot() map[string]interface{} {
	stored := d.settingValues()
	settings := make(map[string]interface{}, len(stored)+8)
	for k, v := range stored {
		settings[k] = v
	}
	delete(settings, setting.AnalyticsSubjectSecret.Key)
	delete(settings, setting.AnalyticsClearedAt.Key)

	settings[setting.NotebookSyncState.Key], settings[setting.NotebookSyncLastError.Key] = d.notebookSyncSettings()
	settings[setting.NewChatHarness.Key] = d.newChatHarness()
	d.home.lastBackupMu.Lock()
	lastBackupAt := d.home.lastBackupAt
	d.home.lastBackupMu.Unlock()
	if !lastBackupAt.IsZero() {
		settings[setting.DBLastBackupAt.Key] = lastBackupAt.Format(time.RFC3339)
	}
	for _, spec := range setting.All() {
		if spec.Kind == setting.Bool && !spec.IsFamily() {
			settings[spec.Key] = strconv.FormatBool(setting.ParseBool(stored[spec.Key]))
		}
	}
	settings[setting.NarrowestTileCols.Key] = strconv.Itoa(resolveNarrowestTileCols(stored[setting.NarrowestTileCols.Key]))
	settings[setting.SidebarWidth.Key] = strconv.Itoa(resolveSidebarWidth(stored[setting.SidebarWidth.Key]))
	settings[setting.AutoSettleArmSeconds.Key] = strconv.Itoa(int(resolveAutoSettleSeconds(stored[setting.AutoSettleArmSeconds.Key], defaultAutoSettleArmSeconds) / time.Second))
	settings[setting.AutoSettleCountdownSeconds.Key] = strconv.Itoa(int(resolveAutoSettleSeconds(stored[setting.AutoSettleCountdownSeconds.Key], defaultAutoSettleCountdownSeconds) / time.Second))
	settings[setting.OpenSentFilesEnabled.Key] = strconv.FormatBool(d.openSentFilesEnabled())
	settings[setting.HeadlessTasksEnabled.Key] = strconv.FormatBool(headless.Enabled())
	settings[setting.HeadlessTasksEnabledStored.Key] = strconv.FormatBool(d.headlessTasksStored())
	if raw, ok := headless.Override(); ok {
		settings[setting.HeadlessTasksEnabledOverride.Key] = raw
	}
	settings[setting.HeadlessContextWindowCap.Key] = strconv.Itoa(resolveContextWindowCap(stored[setting.HeadlessContextWindowCap.Key]))
	settings[setting.ActivityPresenceIdleSeconds.Key] = strconv.Itoa(int(d.presenceIdleLimit() / time.Second))
	if intervals, err := parseActivityIntervals(stored[setting.ActivityIntervals.Key]); err == nil {
		if encoded, err := json.Marshal(intervals); err == nil {
			settings[setting.ActivityIntervals.Key] = string(encoded)
		}
	}

	state, home, lastError := d.outpostSettings()
	settings[setting.OutpostState.Key] = state
	settings[setting.OutpostHome.Key] = home
	settings[setting.OutpostLastError.Key] = lastError
	settings[setting.BroutState.Key] = d.broutEndpointState()
	d.addUpdateSettings(settings)
	return settings
}

func settingShapesCrewLaunch(key string) bool {
	return setting.DefaultTerminalModel.Matches(key) || setting.DefaultTerminalEffort.Matches(key)
}

func (d *Daemon) defaultTerminalModel(agent string) string {
	return strings.TrimSpace(d.setting(setting.DefaultTerminalModel.For(strings.ToLower(strings.TrimSpace(agent)))))
}

func (d *Daemon) defaultTerminalEffort(agent string) string {
	return strings.TrimSpace(d.setting(setting.DefaultTerminalEffort.For(strings.ToLower(strings.TrimSpace(agent)))))
}

func (d *Daemon) launchContextWindowCap(sessionID protocol.SessionID, agent string) int {
	if d.kindOf(protocol.TrimID(sessionID)) != harness.Terminal {
		return 0
	}
	if session := d.store.Get(protocol.TrimID(sessionID)); session != nil {
		if cap := protocol.Deref(session.ContextWindowCap); cap > 0 {
			return cap
		}
	}
	if v := strings.TrimSpace(d.setting(setting.DefaultTerminalContextCap.For(strings.ToLower(strings.TrimSpace(agent))))); v != "" {
		if n, err := strconv.Atoi(v); err == nil && n > 0 {
			return n
		}
	}
	return 0
}

func (d *Daemon) applyHeadlessContextWindowCap() {
	if d.store == nil {
		return
	}
	headless.SetContextWindowCap(resolveContextWindowCap(d.setting(setting.HeadlessContextWindowCap)))
}

func (d *Daemon) headlessTasksStored() bool {
	if d.store == nil {
		return true
	}
	value, ok := headless.ParseSwitch(d.setting(setting.HeadlessTasksEnabled))
	return !ok || value
}

func (d *Daemon) applyHeadlessTasksMode() {
	if d.store == nil {
		return
	}
	headless.SetStoredEnabled(d.headlessTasksStored())
	d.logf("headless tasks: %s", headless.Describe())
}

func validateAutoSettleSeconds(label, value string, minSeconds, maxSeconds int) error {
	trimmed := strings.TrimSpace(value)
	if trimmed == "" {
		return nil
	}
	n, err := strconv.Atoi(trimmed)
	if err != nil {
		return fmt.Errorf("%s must be a whole number of seconds: %s", label, value)
	}
	if n < minSeconds || n > maxSeconds {
		return fmt.Errorf("%s must be between %d and %d seconds", label, minSeconds, maxSeconds)
	}
	return nil
}

func validateNewSessionDestination(value string) error {
	switch strings.TrimSpace(value) {
	case "", DestinationNewWorktree, DestinationMainRepo:
		return nil
	default:
		return fmt.Errorf("new session destination must be %q or %q: %s", DestinationNewWorktree, DestinationMainRepo, value)
	}
}

func validateUIScale(value string) error {
	scale, err := strconv.ParseFloat(value, 64)
	if err != nil {
		return fmt.Errorf("invalid scale value: %s", value)
	}
	if scale < 0.5 || scale > 2.0 {
		return fmt.Errorf("scale must be between 0.5 and 2.0")
	}
	return nil
}

const (
	contextWindowCapMin = 10000
	contextWindowCapMax = 2000000
)

func validateContextWindowCap(value string) error {
	trimmed := strings.TrimSpace(value)
	if trimmed == "" {
		return nil
	}
	n, err := strconv.Atoi(trimmed)
	if err != nil {
		return fmt.Errorf("context window cap must be a whole number of tokens: %s", value)
	}
	if n < contextWindowCapMin || n > contextWindowCapMax {
		return fmt.Errorf("context window cap must be between %d and %d tokens", contextWindowCapMin, contextWindowCapMax)
	}
	return nil
}

func resolveContextWindowCap(stored string) int {
	if trimmed := strings.TrimSpace(stored); trimmed != "" {
		if n, err := strconv.Atoi(trimmed); err == nil && n > 0 {
			return n
		}
	}
	return headless.DefaultContextWindowCap
}

func validateNotebookRoot(key, value string) error {
	if strings.TrimSpace(value) == "" {
		return nil
	}
	_, err := normalizeExternalRoot(value)
	if err != nil {
		return fmt.Errorf("%s %w", key, err)
	}
	return nil
}

func normalizeExternalRoot(value string) (string, error) {
	trimmed := strings.TrimSpace(value)
	if trimmed == "" {
		return "", nil
	}
	path := trimmed
	if strings.HasPrefix(path, "~/") {
		home, err := os.UserHomeDir()
		if err != nil {
			return "", fmt.Errorf("cannot determine home directory: %w", err)
		}
		path = filepath.Join(home, path[2:])
	}
	if !filepath.IsAbs(path) {
		return "", fmt.Errorf("must be an absolute path")
	}
	dataDir := config.DataDir()
	clean := filepath.Clean(path)
	if clean == dataDir || strings.HasPrefix(clean, dataDir+string(filepath.Separator)) {
		return "", fmt.Errorf("must be outside the attn data dir (%s)", dataDir)
	}
	canonRoot := canonicalizeForComparison(clean)
	canonData := canonicalizeForComparison(dataDir)
	if canonRoot == canonData || strings.HasPrefix(canonRoot, canonData+string(filepath.Separator)) {
		return "", fmt.Errorf("must be outside the attn data dir (%s)", dataDir)
	}
	return clean, nil
}

func canonicalizeForComparison(path string) string {
	clean := filepath.Clean(path)
	ancestor := clean
	var remainder []string
	for {
		if _, err := os.Stat(ancestor); err == nil {
			break
		}
		parent := filepath.Dir(ancestor)
		if parent == ancestor {
			return clean
		}
		remainder = append([]string{filepath.Base(ancestor)}, remainder...)
		ancestor = parent
	}
	resolved, err := localMachine().resolveSymlinks(ancestor)
	if err != nil {
		return clean
	}
	return filepath.Join(append([]string{resolved}, remainder...)...)
}

func validateProjectsDirectory(path string) error {
	if path == "" {
		return fmt.Errorf("projects directory cannot be empty")
	}
	if strings.HasPrefix(path, "~/") {
		home, err := os.UserHomeDir()
		if err != nil {
			return fmt.Errorf("cannot determine home directory: %w", err)
		}
		path = filepath.Join(home, path[2:])
	}
	if !filepath.IsAbs(path) {
		return fmt.Errorf("projects directory must be an absolute path")
	}

	info, err := os.Stat(path)
	if os.IsNotExist(err) {
		if err := os.MkdirAll(path, 0o755); err != nil {
			return fmt.Errorf("cannot create directory: %w", err)
		}
		return nil
	}
	if err != nil {
		return fmt.Errorf("cannot access directory: %w", err)
	}
	if !info.IsDir() {
		return fmt.Errorf("path exists but is not a directory")
	}

	return nil
}

func (d *Daemon) validateExecutableSetting(value string) error {
	if strings.TrimSpace(value) == "" {
		return nil
	}

	_, err := d.machineExecutable(value)
	if err != nil {
		return fmt.Errorf("executable not found: %w", err)
	}
	return nil
}

func validateEditorSetting(value string) error {
	editor := strings.TrimSpace(value)
	if editor == "" {
		return nil
	}

	binary := extractCommandBinary(editor)
	if binary == "" {
		return fmt.Errorf("invalid editor command")
	}

	path, err := exec.LookPath(binary)
	if err != nil {
		return fmt.Errorf("executable not found: %w", err)
	}

	info, err := os.Stat(path)
	if err != nil {
		return fmt.Errorf("cannot access executable: %w", err)
	}
	if info.IsDir() {
		return fmt.Errorf("executable path points to a directory")
	}

	return nil
}

func (d *Daemon) validateNewSessionAgent(value string) error {
	agent := strings.TrimSpace(strings.ToLower(value))
	if agent == "" {
		return nil
	}
	if !d.knowsHarness(agent) {
		return fmt.Errorf("unknown agent: %s", value)
	}
	return nil
}

func validateKeybindingsConfig(value string) error {
	trimmed := strings.TrimSpace(value)
	if trimmed == "" {
		return nil
	}
	if !json.Valid([]byte(trimmed)) {
		return fmt.Errorf("keybindings config must be valid JSON")
	}
	return nil
}

func validateModuleKeys(value string) error {
	if strings.TrimSpace(value) == "" {
		return nil
	}
	var keys map[string]map[string]any
	if err := json.Unmarshal([]byte(value), &keys); err != nil {
		return fmt.Errorf("%s is JSON from <module>/<command> to a shortcut, such as {\"tables/export\": {\"key\": \"e\", \"meta\": true}}: %w", setting.ModuleKeys.Key, err)
	}
	for named := range keys {
		module, command, _ := strings.Cut(named, "/")
		if !modules.ValidName(module) || !modules.ValidName(command) {
			return fmt.Errorf("a module command is <module>/<command>, such as tables/export, not %q", named)
		}
	}
	return nil
}

func validateBrowserFavorites(value string) error {
	if strings.TrimSpace(value) == "" {
		return nil
	}
	var favorites []struct {
		URL  string `json:"url"`
		Name string `json:"name"`
	}
	if err := json.Unmarshal([]byte(value), &favorites); err != nil {
		return fmt.Errorf("%s is a JSON list of favorites, such as [{\"url\": \"https://example.com/\", \"name\": \"Example\"}]: %w", setting.BrowserFavorites.Key, err)
	}
	for _, favorite := range favorites {
		page, err := url.Parse(favorite.URL)
		if err != nil || page.Host == "" || page.Scheme != "http" && page.Scheme != "https" {
			return fmt.Errorf("a favorite's url is an http or https address, not %q", favorite.URL)
		}
		if strings.TrimSpace(favorite.Name) == "" {
			return fmt.Errorf("the favorite %s has no name", favorite.URL)
		}
	}
	return nil
}

func validateTheme(value string) error {
	if value != "dark" && value != "light" && value != "system" {
		return fmt.Errorf("invalid theme: %s (must be dark, light, or system)", value)
	}
	return nil
}

func validateIDLabels(value string) error {
	if value != "lantern" && value != "name" {
		return fmt.Errorf("invalid id labels: %s (must be lantern or name)", value)
	}
	return nil
}

func validateChoice(name, value string, choices ...string) error {
	if slices.Contains(choices, value) {
		return nil
	}
	return fmt.Errorf("invalid %s: %s (must be %s)", name, value, strings.Join(choices, ", "))
}

func extractCommandBinary(command string) string {
	if command == "" {
		return ""
	}
	if command[0] == '"' || command[0] == '\'' {
		quote := command[0]
		for i := 1; i < len(command); i++ {
			if command[i] == quote {
				return command[1:i]
			}
		}
		return ""
	}
	fields := strings.Fields(command)
	if len(fields) == 0 {
		return ""
	}
	return fields[0]
}
