package daemon

import (
	"fmt"
	"math"
	"path/filepath"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/colors"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/modeltiers"
	"github.com/victorarias/attn/internal/prreadiness"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/setting"
)

const (
	DestinationNewWorktree = "new_worktree"
	DestinationMainRepo    = "main_repo"
)

func (d *Daemon) setting(s *setting.Setting) string {
	if s.Class == setting.Home {
		if status := d.enrollmentStatus(); !status.IsHome() {
			return s.WithDefault(d.store.CopiedSetting(s.Key, status.CopiedFrom()))
		}
	}
	return s.WithDefault(d.store.GetSetting(s.Key))
}

func (d *Daemon) on(s *setting.Setting) bool {
	return setting.ParseBool(d.setting(s))
}

var settingValidators = map[*setting.Setting]func(*Daemon, string, string) error{
	setting.BroutListen:              func(d *Daemon, key, value string) error { return validateBroutListen(value) },
	setting.ClaudeTerminalExecutable: func(d *Daemon, key, value string) error { return d.validateExecutableSetting(value) },
	setting.CodexTerminalExecutable:  func(d *Daemon, key, value string) error { return d.validateExecutableSetting(value) },
	setting.ModelTierOverrides: func(d *Daemon, key, value string) error {
		_, err := modeltiers.ParseOverrides(value)
		return err
	},
	setting.ProjectsDirectory: func(d *Daemon, key, value string) error {
		return validateProjectsDirectory(value)
	},
	setting.UIScale: func(d *Daemon, key, value string) error {
		return validateUIScale(value)
	},
	setting.GardenScale: func(d *Daemon, key, value string) error {
		if strings.TrimSpace(value) == "" {
			return nil
		}
		return validateUIScale(value)
	},
	setting.EditorExecutable: func(d *Daemon, key, value string) error {
		return validateEditorSetting(value)
	},
	setting.NewSessionAgent: func(d *Daemon, key, value string) error {
		return d.validateNewSessionAgent(value)
	},
	setting.NewChatHarness: func(d *Daemon, key, value string) error {
		return d.validateNewChatHarness(value)
	},
	setting.Theme: func(d *Daemon, key, value string) error {
		return validateTheme(value)
	},
	setting.BotChatShows: func(d *Daemon, key, value string) error {
		return validateChoice("bot chat shows", value, setting.BotChatShowsLast, setting.BotChatShowsSent, setting.BotChatShowsAll)
	},
	setting.IDLabels: func(d *Daemon, key, value string) error {
		return validateIDLabels(value)
	},
	setting.AsksButtonMotion: func(d *Daemon, key, value string) error {
		return validateChoice("asks button motion", value, "off", "arrival", "remind")
	},
	setting.LauncherLists: func(d *Daemon, key, value string) error {
		return validateChoice("launcher lists", value, setting.LauncherListsClisFirst, setting.LauncherListsChatsFirst, setting.LauncherListsClis, setting.LauncherListsChats)
	},
	setting.ChatIdleCompaction: func(d *Daemon, key, value string) error {
		return validateChoice("chat idle compaction", value, setting.ChatIdleCompactionBeforeCacheExpires, setting.ChatIdleCompactionOnReturn, setting.ChatIdleCompactionNever)
	},
	setting.AsksButtonRemindSeconds: func(d *Daemon, key, value string) error {
		return validateChoice("asks button remind seconds", value, "30", "60", "120", "300")
	},
	setting.DesktopAudioVolume: func(d *Daemon, key, value string) error {
		return validateDesktopAudioVolume(value)
	},
	setting.DesktopAudioPack: func(d *Daemon, key, value string) error {
		return validateDesktopAudioPack(value)
	},
	setting.DesktopAudioChannels: func(d *Daemon, key, value string) error {
		return validateDesktopAudioChannels(value)
	},
	setting.ColorScheme: func(d *Daemon, key, value string) error {
		return keyedError(key, colors.CheckScheme(value))
	},
	setting.ColorOverrides: func(d *Daemon, key, value string) error {
		return keyedError(key, colors.CheckOverrides(value))
	},
	setting.NarrowestTileCols: func(d *Daemon, key, value string) error { return validateNarrowestTileCols(value) },
	setting.DelegationRouting: func(d *Daemon, key, value string) error {
		if strings.TrimSpace(value) == "" {
			return nil
		}
		_, err := d.readRouting(value)
		return keyedError(key, err)
	},
	setting.SidebarWidth: func(d *Daemon, key, value string) error { return validateSidebarWidth(value) },
	setting.AutoSettleArmSeconds: func(d *Daemon, key, value string) error {
		return validateAutoSettleSeconds("auto-settle delay", value, autoSettleArmMinSeconds, autoSettleArmMaxSeconds)
	},
	setting.AutoSettleCountdownSeconds: func(d *Daemon, key, value string) error {
		return validateAutoSettleSeconds("auto-settle countdown", value, autoSettleCountdownMinSeconds, autoSettleCountdownMaxSeconds)
	},
	setting.HeadlessContextWindowCap: func(d *Daemon, key, value string) error {
		return validateContextWindowCap(value)
	},
	setting.ActivityConfig: func(d *Daemon, key, value string) error {
		return d.validateActivitySetting(value)
	},
	setting.ModelCallsAgent: func(d *Daemon, key, value string) error {
		return d.validateModelCallsAgent(value)
	},
	setting.ModelCallsModel: func(d *Daemon, key, value string) error { return nil },
	setting.ActivityIntervals: func(d *Daemon, key, value string) error {
		_, err := parseActivityIntervals(value)
		return err
	},
	setting.ActivityPresenceIdleSeconds: func(d *Daemon, key, value string) error {
		return validateBoundedIntSetting(
			"session activity presence idle",
			value,
			activityPresenceIdleMinSeconds,
			activityPresenceIdleMaxSeconds,
		)
	},
	setting.NotebookRoot: func(d *Daemon, key, value string) error {
		value = strings.TrimSpace(value)
		if value == "" {
			return nil
		}
		root, err := expandNotebookRoot(value)
		if err != nil {
			return fmt.Errorf("%s %w", key, err)
		}
		if config.HarnessNotebookRoot() != "" {
			if !filepath.IsAbs(root) {
				return fmt.Errorf("%s must be an absolute path", key)
			}
			return config.RequireWithinHarness(key, root)
		}
		return validateNotebookRoot(key, value)
	},
	setting.PullRequestOwnComments: func(d *Daemon, key, value string) error {
		_, err := prreadiness.ParseOwnComments(value)
		return err
	},
	setting.NotebookAgentEdits: func(d *Daemon, key, value string) error {
		_, err := parseAgentEditPolicy(value)
		return err
	},
	setting.PhonePushRoles: func(d *Daemon, key, value string) error {
		_, err := parsePhonePushRoles(value)
		return err
	},
	setting.PhonePushAsksAlways: func(d *Daemon, key, value string) error {
		_, err := parsePhonePushAsksAlways(value)
		return err
	},
	setting.SidebarScreen:    func(d *Daemon, key, value string) error { return validatePickedScreen(value) },
	setting.ShelfScreen:      func(d *Daemon, key, value string) error { return validatePickedScreen(value) },
	setting.FileOpeners:      func(d *Daemon, key, value string) error { return validateFileOpeners(value) },
	setting.ModuleKeys:       func(d *Daemon, key, value string) error { return validateModuleKeys(value) },
	setting.BrowserFavorites: func(d *Daemon, key, value string) error { return validateBrowserFavorites(value) },
	setting.GardenTenderResume: func(d *Daemon, key, value string) error {
		switch strings.ToLower(strings.TrimSpace(value)) {
		case "", "on", "off":
			return nil
		}
		return fmt.Errorf("garden.tender_resume is on or off, not %q", value)
	},
	setting.KeybindingsConfig: func(d *Daemon, key, value string) error {
		return validateKeybindingsConfig(value)
	},
	setting.SessionsFilters: func(d *Daemon, key, value string) error {
		return validateSessionsFilters(value)
	},
	setting.TerminalExecutable:        func(d *Daemon, key, value string) error { return d.validateExecutableSetting(value) },
	setting.ChatExecutable:            func(d *Daemon, key, value string) error { return d.validateExecutableSetting(value) },
	setting.NewSessionDestination:     func(d *Daemon, key, value string) error { return validateNewSessionDestination(value) },
	setting.DefaultTerminalContextCap: func(d *Daemon, key, value string) error { return validateContextWindowCap(value) },
	setting.WorktreeCleanupIdleDays:   func(d *Daemon, key, value string) error { return validateWorktreeCleanupIdleDays(value) },
	setting.CodeNavIdleStop:           func(d *Daemon, key, value string) error { return validateCodeNavIdleStop(value) },
	setting.CodeNavDefinition:         func(d *Daemon, key, value string) error { return validateCodeNavDefinition(value) },
	setting.CodeNavSetupOffer:         func(d *Daemon, key, value string) error { return validateCodeNavSetupOffer(value) },
	setting.SessionCostPrice: func(d *Daemon, key, value string) error {
		_, err := sessioncost.ParseOverrides(map[string]string{key: value})
		return err
	},
	setting.SessionCostBilledAs: func(d *Daemon, key, value string) error { return sessioncost.ValidateBilledAs(key, value) },
}

func init() {
	for _, spec := range setting.All() {
		if spec.Kind == setting.Checked && settingValidators[spec] == nil {
			panic("setting " + spec.Key + " is declared Checked and has no validator in settingValidators")
		}
	}
}

func lookupSetting(key string) (*setting.Setting, bool) {
	spec, ok := setting.Lookup(key)
	if !ok || spec.Internal {
		return nil, false
	}
	if (spec == setting.TerminalExecutable || spec == setting.ChatExecutable) && spec.Key != key {
		if _, known := isAgentExecutableSettingKey(key); !known {
			return nil, false
		}
	}
	return spec, true
}

func writableSetting(key string) (*setting.Setting, error) {
	spec, ok := lookupSetting(key)
	if !ok {
		return nil, fmt.Errorf("unknown setting: %s", key)
	}
	if spec.IsFamily() && spec.Key == key {
		return nil, fmt.Errorf("setting %s requires a concrete key; replace its placeholders", key)
	}
	if spec.SetBy != "" {
		return nil, fmt.Errorf("setting %s is set with %s", key, spec.SetBy)
	}
	if spec.ReadOnly() {
		return nil, fmt.Errorf("setting %s is read-only", key)
	}
	return spec, nil
}

func validateSetting(d *Daemon, spec *setting.Setting, key, value string) error {
	if strings.TrimSpace(value) == "" && (spec.Kind == setting.Bool || spec.Default != "") {
		return nil
	}
	switch spec.Kind {
	case setting.Bool:
		return validateBooleanSetting(value)
	case setting.Checked:
		return settingValidators[spec](d, key, value)
	default:
		return nil
	}
}

func validateBooleanSetting(value string) error {
	switch strings.TrimSpace(strings.ToLower(value)) {
	case "true", "false":
		return nil
	default:
		return fmt.Errorf("invalid boolean value: %s", value)
	}
}

func resolveBoundedIntSetting(value string, fallback, min, max int) int {
	n, err := strconv.Atoi(strings.TrimSpace(value))
	if err != nil || n < min || n > max {
		return fallback
	}
	return n
}

func validateBoundedIntSetting(label, value string, min, max int) error {
	n, err := strconv.Atoi(strings.TrimSpace(value))
	if err != nil {
		return fmt.Errorf("%s must be a whole number", label)
	}
	if n < min || n > max {
		return fmt.Errorf("%s must be between %d and %d", label, min, max)
	}
	return nil
}

func validateWorktreeCleanupIdleDays(value string) error {
	return validateBoundedIntSetting("worktree cleanup idle days", value, 1, maxWorktreeCleanupIdleDays)
}

const defaultNarrowestTileCols = 66

func validateNarrowestTileCols(value string) error {
	trimmed := strings.TrimSpace(value)
	if trimmed == "" {
		return nil
	}
	if n, err := strconv.Atoi(trimmed); err != nil || n < 1 {
		return fmt.Errorf("%s must be a positive whole number, got %q", setting.NarrowestTileCols, value)
	}
	return nil
}

func resolveNarrowestTileCols(value string) int {
	return resolveBoundedIntSetting(value, defaultNarrowestTileCols, 1, math.MaxInt)
}

const (
	defaultSidebarWidthPx = 240
	narrowestSidebarPx    = 200
	widestSidebarPx       = 600
)

func validateSidebarWidth(value string) error {
	trimmed := strings.TrimSpace(value)
	if trimmed == "" {
		return nil
	}
	if n, err := strconv.Atoi(trimmed); err != nil || n < narrowestSidebarPx || n > widestSidebarPx {
		return fmt.Errorf("%s must be a whole number from %d to %d, got %q", setting.SidebarWidth, narrowestSidebarPx, widestSidebarPx, value)
	}
	return nil
}

func resolveSidebarWidth(value string) int {
	return resolveBoundedIntSetting(value, defaultSidebarWidthPx, narrowestSidebarPx, widestSidebarPx)
}

func (d *Daemon) settingValues() map[string]string {
	values := d.storedSettingValues()
	setting.FillDefaults(values)
	return values
}

func (d *Daemon) storedSettingValues() map[string]string {
	values := map[string]string{}
	for key, value := range d.store.GetAllSettings() {
		values[d.wireSettingKey(key)] = value
	}
	status := d.enrollmentStatus()
	if status.IsHome() {
		return values
	}
	for key := range values {
		if setting.ClassOf(key) == setting.Home {
			delete(values, key)
		}
	}
	for key, value := range d.store.CopiedSettings(status.CopiedFrom()) {
		values[d.wireSettingKey(key)] = value
	}
	return values
}

func keyedError(key string, err error) error {
	if err == nil {
		return nil
	}
	return fmt.Errorf("%s: %w", key, err)
}
