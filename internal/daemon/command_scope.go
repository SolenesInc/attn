package daemon

import (
	"encoding/json"
	"errors"
	"slices"
	"strconv"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/store"
)

type commandScopeKind uint8

const (
	scopeUnregistered commandScopeKind = iota
	scopeGlobal
	scopeProfile
)

type commandScopeRule struct {
	scope         commandScopeKind
	authorize     func(d *Daemon, profileID string, msg any) error
	handlerScoped bool
	reason        string
}

func globalScope(reason string) commandScopeRule {
	return commandScopeRule{scope: scopeGlobal, reason: reason}
}

func profileHandlerScoped() commandScopeRule {
	return commandScopeRule{scope: scopeProfile, handlerScoped: true}
}

func profileAuthorized(fn func(d *Daemon, profileID string, msg any) error) commandScopeRule {
	return commandScopeRule{scope: scopeProfile, authorize: fn}
}

func profileAuthorizedAndScoped(fn func(d *Daemon, profileID string, msg any) error) commandScopeRule {
	return commandScopeRule{scope: scopeProfile, authorize: fn, handlerScoped: true}
}

var (
	commandScopesOnce   sync.Once
	wsCommandScopes     map[string]commandScopeRule
	socketCommandScopes map[string]commandScopeRule
)

func initCommandScopes() {
	commandScopesOnce.Do(func() {
		wsCommandScopes = buildWSCommandScopes()
		socketCommandScopes = buildSocketCommandScopes()
	})
}

func wsCommandScopeTable() map[string]commandScopeRule {
	initCommandScopes()
	return wsCommandScopes
}

func socketCommandScopeTable() map[string]commandScopeRule {
	initCommandScopes()
	return socketCommandScopes
}

func buildWSCommandScopes() map[string]commandScopeRule {
	return map[string]commandScopeRule{
		protocol.CmdClientHello:   globalScope("initial handshake before profile selection"),
		protocol.CmdProfileCreate: globalScope("profile switcher creates new profile"),
		protocol.CmdProfileRename: globalScope("profile switcher renames live profiles"),
		protocol.CmdProfileDelete: globalScope("profile switcher deletes empty profile"),
		protocol.CmdProfileSelect: globalScope("profile switcher switches client profile"),

		protocol.CmdAddOutpost:               globalScope("outposts are home-wide"),
		protocol.CmdRemoveOutpost:            globalScope("outposts are home-wide"),
		protocol.CmdRepairOutpost:            globalScope("outposts are home-wide"),
		protocol.CmdUpdateOutpost:            globalScope("outposts are home-wide"),
		protocol.CmdConnectOutpostInTerminal: globalScope("outpost setup terminal is home-wide"),
		protocol.CmdHomeMove:                 globalScope("home move is machine/home-wide"),
		protocol.CmdHomeMoveStatus:           globalScope("home move status is machine/home-wide"),
		protocol.CmdHomeMoveRollback:         globalScope("home move rollback is machine/home-wide"),
		protocol.CmdListPlugins:              globalScope("installed plugins are machine-wide"),
		protocol.CmdInstallPlugin:            globalScope("installed plugins are machine-wide"),
		protocol.CmdReloadPlugin:             globalScope("installed plugins are machine-wide"),
		protocol.CmdUpdatePlugin:             globalScope("installed plugins are machine-wide"),
		protocol.CmdUninstallPlugin:          globalScope("installed plugins are machine-wide"),
		protocol.CmdRemovePlugin:             globalScope("installed plugins are machine-wide"),
		protocol.CmdSetPluginPriority:        globalScope("plugin priorities are machine-wide"),
		protocol.CmdSetPluginEnabled:         globalScope("plugin enabled state is machine-wide"),
		protocol.CmdHarnessLogo:              globalScope("harness logos are static machine-wide assets"),
		protocol.CmdHarnessModels:            profileHandlerScoped(),
		protocol.CmdChatInstall:              globalScope("harness installation is machine-wide"),
		protocol.CmdChatProviders:            globalScope("chat provider accounts are machine-wide"),
		protocol.CmdChatRemove:               globalScope("chat provider accounts are machine-wide"),
		protocol.CmdChatSignIn:               globalScope("chat provider sign-in is machine-wide"),
		protocol.CmdChatSignInAnswer:         globalScope("chat provider sign-in is machine-wide"),
		protocol.CmdChatSignOut:              globalScope("chat provider sign-out is machine-wide"),
		protocol.CmdMachinesRead:             globalScope("enrolled machines and vitals are home-wide"),
		protocol.CmdSetMachineGroups:         globalScope("machine groups are home-wide"),
		protocol.CmdMachineProcesses:         profileHandlerScoped(),
		protocol.CmdMachineSignal:            globalScope("OS process signal is machine-wide"),
		protocol.CmdRepositoriesRead:         globalScope("discovered repositories on disk are machine-wide"),
		protocol.CmdRepositoryResolve:        globalScope("repository resolution on disk is machine-wide"),
		protocol.CmdRepositoryPin:            globalScope("repository pin preferences are home-wide"),
		protocol.CmdRepositoryDefaultClone:   globalScope("repository default clone choices are home-wide"),
		protocol.CmdGetRepoInfo:              globalScope("git repository inspection on disk is machine-wide"),
		protocol.CmdBrowseDirectory:          globalScope("filesystem directory picker is machine-wide"),
		protocol.CmdInspectPath:              globalScope("filesystem path inspection is machine-wide"),
		protocol.CmdBroutApply:               globalScope("brout gateway config is machine-wide"),
		protocol.CmdBroutTest:                globalScope("brout gateway test is machine-wide"),

		protocol.CmdApprovePR:                 globalScope("GitHub PRs are home-wide"),
		protocol.CmdMergePR:                   globalScope("GitHub PRs are home-wide"),
		protocol.CmdMutePR:                    globalScope("GitHub PR mute state is home-wide"),
		protocol.CmdMuteRepo:                  globalScope("GitHub repo mute state is home-wide"),
		protocol.CmdMuteAuthor:                globalScope("GitHub author mute state is home-wide"),
		protocol.CmdRefreshPRs:                globalScope("GitHub PR polling is home-wide"),
		protocol.CmdFetchPRDetails:            globalScope("GitHub PR details are home-wide"),
		protocol.CmdPRVisited:                 globalScope("GitHub PR visited state is home-wide"),
		protocol.CmdClearWarnings:             globalScope("daemon warnings are daemon-wide"),
		protocol.CmdDelegationPreferencesGet:  globalScope("delegation preferences are home-wide"),
		protocol.CmdDelegationPreferencesSave: globalScope("delegation preferences are home-wide"),
		protocol.CmdBusStatusGet:              globalScope("event bus status is daemon-wide"),
		protocol.CmdBusSetConsumerEnabled:     globalScope("event bus consumer state is daemon-wide"),
		protocol.CmdListAnalyticsRecords:      globalScope("analytics outbox is install-wide"),
		protocol.CmdGetAnalyticsStatus:        globalScope("analytics status is install-wide"),
		protocol.CmdClearAnalyticsRecords:     globalScope("analytics outbox is install-wide"),
		protocol.CmdForgetAnalyticsInstall:    globalScope("analytics install id is install-wide"),
		protocol.CmdSetTerminalTheme:          globalScope("terminal theme is app/daemon-wide"),
		protocol.CmdSetClientPresence:         globalScope("client presence is per-connection"),
		protocol.CmdAutomationSchedulePreview: globalScope("stateless cron schedule preview"),
		protocol.CmdAutomationValidate:        globalScope("stateless automation YAML validation"),
		protocol.CmdCourierAck:                globalScope("courier ack is bound to the client's own couriers"),
		protocol.CmdCourierClose:              globalScope("courier close is bound to the client's own couriers"),
		protocol.CmdCalloutResult:             globalScope("request-correlated reply from the connected app"),
		protocol.CmdAppPerformanceResult:      globalScope("request-correlated reply from the connected app"),
		protocol.CmdBrowserControlResult:      globalScope("request-correlated reply from the connected app"),
		protocol.CmdViewTileResult:            globalScope("request-correlated reply from the connected app"),

		protocol.CmdStartUpdate: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.StartUpdateMessage)
			return d.requireUpdateRequestInProfile(selected, protocol.Deref(m.UpdateRequestID))
		}),
		protocol.CmdDeclineUpdate: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.DeclineUpdateMessage)
			return d.requireUpdateRequestInProfile(selected, m.UpdateRequestID)
		}),

		protocol.CmdDesktopCreate: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, msg.(*protocol.DesktopCreateMessage).ProfileID)
		}),
		protocol.CmdDesktopSetOrder: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.DesktopSetOrderMessage)
			if err := d.requireClientProfile(selected, m.ProfileID); err != nil {
				return err
			}
			for _, id := range m.DesktopIds {
				if err := d.requireDesktopInProfile(selected, id); err != nil {
					return err
				}
			}
			return nil
		}),
		protocol.CmdDesktopSetCurrent: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.DesktopSetCurrentMessage)
			if err := d.requireClientProfile(selected, m.ProfileID); err != nil {
				return err
			}
			return d.requireDesktopInProfile(selected, m.DesktopID)
		}),
		protocol.CmdDesktopResetHome: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, msg.(*protocol.DesktopResetHomeMessage).ProfileID)
		}),
		protocol.CmdDesktopClose: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.DesktopCloseMessage).DesktopID)
		}),
		protocol.CmdDesktopRename: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.DesktopRenameMessage).DesktopID)
		}),
		protocol.CmdDesktopReorder: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.DesktopReorderMessage)
			if err := d.requireDesktopInProfile(selected, m.DesktopID); err != nil {
				return err
			}
			if err := d.requireDesktopInProfile(selected, protocol.Deref(m.PreviousDesktopID)); err != nil {
				return err
			}
			return d.requireDesktopInProfile(selected, protocol.Deref(m.NextDesktopID))
		}),
		protocol.CmdDesktopSetActivePane: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.DesktopSetActivePaneMessage).DesktopID)
		}),
		protocol.CmdDesktopShowSession: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			show := msg.(*protocol.DesktopShowSessionMessage)
			if err := d.requireSessionInProfile(selected, show.SessionID); err != nil || show.BesideSessionID == nil {
				return err
			}
			return d.requireSessionInProfile(selected, *show.BesideSessionID)
		}),
		protocol.CmdDesktopShowLeaf: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.DesktopShowLeafMessage)
			if err := d.requireDesktopInProfile(selected, m.DesktopID); err != nil {
				return err
			}
			return d.requireTileInProfile(selected, m.LeafID)
		}),
		protocol.CmdDesktopMoveLeaf: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.DesktopMoveLeafMessage)
			if err := d.requireDesktopInProfile(selected, m.SourceDesktopID); err != nil {
				return err
			}
			return d.requireDesktopInProfile(selected, protocol.Deref(m.TargetDesktopID))
		}),
		protocol.CmdDesktopRemoveLeaf: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.DesktopRemoveLeafMessage).DesktopID)
		}),
		protocol.CmdDesktopCloseTile: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.DesktopCloseTileMessage).DesktopID)
		}),
		protocol.CmdDesktopSetSplitRatio: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.DesktopSetSplitRatioMessage).DesktopID)
		}),
		protocol.CmdDesktopMoveInStack: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.DesktopMoveInStackMessage).DesktopID)
		}),
		protocol.CmdDesktopSetAccordion: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.DesktopSetAccordionMessage).DesktopID)
		}),
		protocol.CmdDesktopSetWantedCols: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.DesktopSetWantedColsMessage).DesktopID)
		}),
		protocol.CmdDesktopSetNarrowestCols: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.DesktopSetNarrowestColsMessage).DesktopID)
		}),
		protocol.CmdDesktopPopOutLeaf: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.DesktopPopOutLeafMessage).DesktopID)
		}),
		protocol.CmdDesktopBringBackLeaf: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.DesktopBringBackLeafMessage).DesktopID)
		}),
		protocol.CmdDesktopDockTile: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.DesktopDockTileMessage)
			if err := d.requireDesktopInProfile(selected, m.DesktopID); err != nil {
				return err
			}
			return d.requireSessionInProfile(selected, protocol.Deref(m.TileSessionID))
		}),
		protocol.CmdDesktopUpdateTile: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.DesktopUpdateTileMessage)
			if err := d.requireDesktopInProfile(selected, m.DesktopID); err != nil {
				return err
			}
			return d.requireSessionInProfile(selected, protocol.Deref(m.TileSessionID))
		}),
		protocol.CmdForkOfferOpen: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.ForkOfferOpenMessage).SessionID)
		}),
		protocol.CmdForkOfferDismiss: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.ForkOfferDismissMessage).SessionID)
		}),
		protocol.CmdLaunchDesktopGet: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.LaunchDesktopGetMessage)
			return d.requireLaunchDesktopInProfile(selected, string(m.Kind), m.ItemID, nil)
		}),
		protocol.CmdLaunchDesktopSet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.LaunchDesktopSetMessage)
			if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(selected, protocol.Deref(m.SourceSessionID)); err != nil {
				return err
			}
			return d.requireLaunchDesktopInProfile(selected, string(m.Kind), m.ItemID, m.Setting)
		}),

		protocol.CmdAgentCatalog: profileHandlerScoped(),
		protocol.CmdGetSettings: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.GetSettingsMessage)
			if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			return d.requireSessionInProfile(selected, protocol.Deref(m.SourceSessionID))
		}),
		protocol.CmdSetSetting: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.SetSettingMessage)
			if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			return d.requireSessionInProfile(selected, protocol.Deref(m.SourceSessionID))
		}),
		protocol.CmdHomePaths: profileHandlerScoped(),
		protocol.CmdHomePathSet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireHomePathInProfile(selected, msg.(*protocol.HomePathSetMessage))
		}),
		protocol.CmdHomeFix: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			member := strings.TrimSpace(protocol.Deref(msg.(*protocol.HomeFixMessage).Member))
			if member == "" {
				return nil
			}
			return d.requireCrewRequestInProfile(selected, nil, nil, member)
		}),
		protocol.CmdPhonesGet: profileHandlerScoped(),
		protocol.CmdPhonePairBegin: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, msg.(*protocol.PhonePairBeginMessage).ProfileID)
		}),
		protocol.CmdPhonePairCancel: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, msg.(*protocol.PhonePairCancelMessage).ProfileID)
		}),
		protocol.CmdPhonePairingRevoke: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, msg.(*protocol.PhonePairingRevokeMessage).ProfileID)
		}),
		protocol.CmdPhonePairingPushPrefsSet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, msg.(*protocol.PhonePairingPushPrefsSetMessage).ProfileID)
		}),
		protocol.CmdSessionPushBellSet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.SessionPushBellSetMessage).SessionID)
		}),
		protocol.CmdSessionPushBellClear: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.SessionPushBellClearMessage).SessionID)
		}),
		protocol.CmdSendersGet:       profileHandlerScoped(),
		protocol.CmdSenderPairDecide: profileHandlerScoped(),
		protocol.CmdSenderUnpair: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, protocol.Deref(msg.(*protocol.SenderUnpairMessage).ProfileID))
		}),
		protocol.CmdModelCosts: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, protocol.Deref(msg.(*protocol.ModelCostsMessage).ProfileID))
		}),
		protocol.CmdGetCommandUsage: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, msg.(*protocol.GetCommandUsageMessage).ProfileID)
		}),
		protocol.CmdRecordCommandUsage: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, msg.(*protocol.RecordCommandUsageMessage).ProfileID)
		}),
		protocol.CmdRecordAnalytics: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, protocol.Deref(msg.(*protocol.RecordAnalyticsMessage).SessionID))
		}),

		protocol.CmdSessionList: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, protocol.Deref(msg.(*protocol.SessionListMessage).ProfileID))
		}),
		protocol.CmdSessionShow: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.SessionShowMessage).SessionID)
		}),
		protocol.CmdResolveSessions: profileHandlerScoped(),
		protocol.CmdSessionReopen: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.SessionReopenMessage).SessionID)
		}),
		protocol.CmdSpawnSession: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.SpawnSessionMessage)
			if err := d.requireClientProfile(selected, m.ProfileID); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(selected, protocol.Deref(m.SpawnedFrom)); err != nil {
				return err
			}
			if m.Placement != nil {
				if err := d.requireDesktopInProfile(selected, protocol.Deref(m.Placement.DesktopID)); err != nil {
					return err
				}
				if err := d.requireAskInProfile(selected, protocol.Deref(m.Placement.AskID)); err != nil {
					return err
				}
			}
			return nil
		}),
		protocol.CmdRetryLaunch: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.RetryLaunchMessage).SessionID)
		}),
		protocol.CmdUnregister: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.UnregisterMessage).ID)
		}),
		protocol.CmdKillSession: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.KillSessionMessage).ID)
		}),
		protocol.CmdReloadSession: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.ReloadSessionMessage).ID)
		}),
		protocol.CmdRenameSession: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.RenameSessionMessage).SessionID)
		}),
		protocol.CmdSetSessionPriority: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.SetSessionPriorityMessage).SessionID)
		}),
		protocol.CmdSetSessionRouting: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.SetSessionRoutingMessage).SessionID)
		}),
		protocol.CmdSetSessionContextWindowCap: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.SetSessionContextWindowCapMessage).SessionID)
		}),
		protocol.CmdSettleTurn: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.SettleTurnMessage).SessionID)
		}),
		protocol.CmdSnoozeTurn: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.SnoozeTurnMessage)
			if err := d.requireSessionInProfile(selected, protocol.Deref(m.CallerSessionID)); err != nil {
				return err
			}
			return d.requireSessionInProfile(selected, m.SessionID)
		}),
		protocol.CmdWakeTurn: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.WakeTurnMessage)
			if err := d.requireSessionInProfile(selected, protocol.Deref(m.CallerSessionID)); err != nil {
				return err
			}
			return d.requireSessionInProfile(selected, m.SessionID)
		}),
		protocol.CmdWaitSession: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.WaitSessionMessage).SessionID)
		}),
		protocol.CmdCancelCountdown: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.CancelCountdownMessage).SessionID)
		}),
		protocol.CmdAttachSession: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireTerminalInProfile(selected, msg.(*protocol.AttachSessionMessage).ID)
		}),
		protocol.CmdDetachSession: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireTerminalInProfile(selected, msg.(*protocol.DetachSessionMessage).ID)
		}),
		protocol.CmdGetScreenSnapshot: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireTerminalInProfile(selected, msg.(*protocol.GetScreenSnapshotMessage).ID)
		}),
		protocol.CmdGetKittyImage: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireTerminalInProfile(selected, msg.(*protocol.GetKittyImageMessage).ID)
		}),
		protocol.CmdPtyInput: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireTerminalInProfile(selected, msg.(*protocol.PtyInputMessage).ID)
		}),
		protocol.CmdPtyResize: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireTerminalInProfile(selected, msg.(*protocol.PtyResizeMessage).ID)
		}),
		protocol.CmdTerminalPointerActivity: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireTerminalInProfile(selected, msg.(*protocol.TerminalPointerActivityMessage).ID)
		}),
		protocol.CmdTerminalFocus: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireTerminalInProfile(selected, msg.(*protocol.TerminalFocusMessage).ID)
		}),
		protocol.CmdTerminalReadText: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireTerminalInProfile(selected, msg.(*protocol.TerminalReadTextMessage).TerminalID)
		}),
		protocol.CmdSupportSnapshot: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireSupportTerminalsInProfile(selected, msg.(*protocol.SupportSnapshotMessage).RuntimeIds)
		}),
		protocol.CmdSessionMessagesGet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.SessionMessagesGetMessage).SessionID)
		}),
		protocol.CmdSessionAnnotationsGet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.SessionAnnotationsGetMessage).SessionID)
		}),
		protocol.CmdSessionAnnotationsSave: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.SessionAnnotationsSaveMessage).SessionID)
		}),
		protocol.CmdSessionAnnotationsClear: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.SessionAnnotationsClearMessage).SessionID)
		}),
		protocol.CmdSessionAnnotationsSubmit: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, msg.(*protocol.SessionAnnotationsSubmitMessage).SessionID)
		}),
		protocol.CmdMarkdownAnnotationsGet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSeedRefInProfile(selected, protocol.Deref(msg.(*protocol.MarkdownAnnotationsGetMessage).SeedID), true)
		}),
		protocol.CmdMarkdownAnnotationsSave: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSeedRefInProfile(selected, protocol.Deref(msg.(*protocol.MarkdownAnnotationsSaveMessage).SeedID), false)
		}),
		protocol.CmdMarkdownAnnotationsSubmit: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.MarkdownAnnotationsSubmitMessage)
			if err := d.requireSeedRefInProfile(selected, protocol.Deref(m.SeedID), false); err != nil {
				return err
			}
			if err := d.requireSeedRefInProfile(selected, protocol.Deref(m.TargetSeedID), false); err != nil {
				return err
			}
			if target := protocol.SessionID(strings.TrimSpace(protocol.Deref(m.TargetSessionID))); target != "" {
				return d.requireSessionInProfile(selected, target)
			}
			return nil
		}),
		protocol.CmdChatWatch: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireChatInProfile(selected, msg.(*protocol.ChatWatchMessage).SessionID)
		}),
		protocol.CmdChatRows: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireChatInProfile(selected, msg.(*protocol.ChatRowsMessage).SessionID)
		}),
		protocol.CmdChatSend: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireChatInProfile(selected, msg.(*protocol.ChatSendMessage).SessionID)
		}),
		protocol.CmdChatStop: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireChatInProfile(selected, msg.(*protocol.ChatStopMessage).SessionID)
		}),
		protocol.CmdChatApprove: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireChatInProfile(selected, msg.(*protocol.ChatApproveMessage).SessionID)
		}),
		protocol.CmdChatContinue: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireChatInProfile(selected, msg.(*protocol.ChatContinueMessage).SessionID)
		}),
		protocol.CmdChatModel: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireChatInProfile(selected, msg.(*protocol.ChatModelMessage).SessionID)
		}),
		protocol.CmdChatPermissionMode: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireChatInProfile(selected, msg.(*protocol.ChatPermissionModeMessage).SessionID)
		}),
		protocol.CmdApprovalRules: profileHandlerScoped(),
		protocol.CmdApprovalRuleRevoke: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireApprovalRuleInProfile(selected, msg.(*protocol.ApprovalRuleRevokeMessage).ID)
		}),

		protocol.CmdDelegate: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.DelegateMessage)
			if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			return d.requireSessionInProfile(selected, protocol.Deref(m.SourceSessionID))
		}),
		protocol.CmdDelegateStatus: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.DelegateStatusMessage)
			if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(selected, protocol.Deref(m.SourceSessionID)); err != nil {
				return err
			}
			return d.requireDelegationOperationInProfile(selected, m.ID)
		}),
		protocol.CmdCrewStart: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.CrewStartMessage)
			return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
		}),
		protocol.CmdCrewCharterGet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.CrewCharterGetMessage)
			return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
		}),
		protocol.CmdCrewCharterSet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.CrewCharterSetMessage)
			return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
		}),
		protocol.CmdCrewHandoffsGet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.CrewHandoffsGetMessage)
			return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
		}),
		protocol.CmdCrewHandoffGet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.CrewHandoffGetMessage)
			return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
		}),
		protocol.CmdCrewClose: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.CrewCloseMessage)
			return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
		}),
		protocol.CmdCrewApply: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.CrewApplyMessage)
			return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
		}),
		protocol.CmdCrewRename: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.CrewRenameMessage)
			return d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member)
		}),
		protocol.CmdCrewSet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.CrewSetMessage)
			if err := d.requireCrewRequestInProfile(selected, m.ProfileID, m.SourceSessionID, m.Member); err != nil {
				return err
			}
			if m.LaunchDesktopSetting != nil {
				return d.requireDesktopInProfile(selected, protocol.Deref(m.LaunchDesktopSetting.DesktopID))
			}
			return nil
		}),
		protocol.CmdBotNew: profileHandlerScoped(),
		protocol.CmdBotSet: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireBotInProfile(selected, msg.(*protocol.BotSetMessage).Bot)
		}),
		protocol.CmdBotRevert: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireBotInProfile(selected, msg.(*protocol.BotRevertMessage).Bot)
		}),
		protocol.CmdBotVersionsGet: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireBotInProfile(selected, msg.(*protocol.BotVersionsGetMessage).Bot)
		}),
		protocol.CmdAutomationStatesGet: profileHandlerScoped(),
		protocol.CmdAutomationVersionsGet: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireAutomationInProfile(selected, msg.(*protocol.AutomationVersionsGetMessage).DefinitionID)
		}),
		protocol.CmdBotRemove: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireBotInProfile(selected, msg.(*protocol.BotRemoveMessage).Bot)
		}),
		protocol.CmdRoutineNew: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireBotInProfile(selected, msg.(*protocol.RoutineNewMessage).Bot)
		}),
		protocol.CmdRoutineSet: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireRoutineInProfile(selected, msg.(*protocol.RoutineSetMessage).Routine)
		}),
		protocol.CmdRoutineRemove: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireRoutineInProfile(selected, msg.(*protocol.RoutineRemoveMessage).Routine)
		}),
		protocol.CmdRoutineRun: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireRoutineInProfile(selected, msg.(*protocol.RoutineRunMessage).Routine)
		}),
		protocol.CmdRoutineRevert: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireRoutineInProfile(selected, msg.(*protocol.RoutineRevertMessage).Routine)
		}),
		protocol.CmdAutomationDefinitionsGet: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.AutomationDefinitionsGetMessage)
			if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			return d.requireSessionInProfile(selected, protocol.Deref(m.SourceSessionID))
		}),
		protocol.CmdAutomationApply: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.AutomationApplyMessage)
			if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(selected, protocol.Deref(m.SourceSessionID)); err != nil {
				return err
			}
			if m.ExpectedID != nil {
				if err := d.requireAutomationInProfile(selected, *m.ExpectedID); err != nil {
					return err
				}
			}
			if m.LaunchDesktopSetting != nil {
				return d.requireDesktopInProfile(selected, protocol.Deref(m.LaunchDesktopSetting.DesktopID))
			}
			return nil
		}),
		protocol.CmdAutomationDefinitionGet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.AutomationDefinitionGetMessage)
			if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(selected, protocol.Deref(m.SourceSessionID)); err != nil {
				return err
			}
			return d.requireAutomationInProfile(selected, m.DefinitionID)
		}),
		protocol.CmdAutomationRunsGet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.AutomationRunsGetMessage)
			if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(selected, protocol.Deref(m.SourceSessionID)); err != nil {
				return err
			}
			return d.requireAutomationInProfile(selected, m.DefinitionID)
		}),
		protocol.CmdAutomationSetEnabled: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.AutomationSetEnabledMessage)
			if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(selected, protocol.Deref(m.SourceSessionID)); err != nil {
				return err
			}
			return d.requireAutomationInProfile(selected, m.DefinitionID)
		}),
		protocol.CmdAutomationDelete: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.AutomationDeleteMessage)
			if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(selected, protocol.Deref(m.SourceSessionID)); err != nil {
				return err
			}
			return d.requireAutomationInProfile(selected, m.DefinitionID)
		}),
		protocol.CmdAutomationCleanup: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.AutomationCleanupMessage)
			if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(selected, protocol.Deref(m.SourceSessionID)); err != nil {
				return err
			}
			return d.requireAutomationInProfile(selected, m.DefinitionID)
		}),
		protocol.CmdAutomationRun: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.AutomationRunMessage)
			if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(selected, protocol.Deref(m.SourceSessionID)); err != nil {
				return err
			}
			return d.requireAutomationInProfile(selected, m.DefinitionID)
		}),
		protocol.CmdTaskList: profileHandlerScoped(),
		protocol.CmdTaskRetry: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireTaskInProfile(selected, msg.(*protocol.TaskRetryMessage).TaskID)
		}),
		protocol.CmdNotificationList: profileHandlerScoped(),
		protocol.CmdNotificationMarkRead: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireNotificationInProfile(selected, protocol.Deref(msg.(*protocol.NotificationMarkReadMessage).NotificationID))
		}),
		protocol.CmdSetVentDismissed: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireVentInProfile(selected, msg.(*protocol.SetVentDismissedMessage).VentID)
		}),
		protocol.CmdSetVentSend: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireVentInProfile(selected, msg.(*protocol.SetVentSendMessage).VentID)
		}),
		protocol.CmdSetVentKind: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireVentInProfile(selected, msg.(*protocol.SetVentKindMessage).VentID)
		}),
		protocol.CmdPlantVentSeed: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireVentInProfile(selected, msg.(*protocol.PlantVentSeedMessage).VentID)
		}),
		protocol.CmdUnplantVentSeed: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireVentInProfile(selected, msg.(*protocol.UnplantVentSeedMessage).VentID)
		}),

		protocol.CmdModuleProgramSet: profileHandlerScoped(),
		protocol.CmdRunModuleCommand: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, msg.(*protocol.RunModuleCommandMessage).ProfileID)
		}),
		protocol.CmdChangeModuleData: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, msg.(*protocol.ChangeModuleDataMessage).ProfileID)
		}),
		protocol.CmdModulePictureRead: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, msg.(*protocol.ModulePictureReadMessage).ProfileID)
		}),
		protocol.CmdModuleScreenReport: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.ModuleScreenReportMessage)
			if !m.Runs {
				return nil
			}
			return d.requireDesktopInProfile(selected, m.DesktopID)
		}),
		protocol.CmdSurfaceAction: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, msg.(*protocol.SurfaceActionMessage).ProfileID)
		}),
		protocol.CmdAskAnswer: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireAskInProfile(selected, msg.(*protocol.AskAnswerMessage).AskID)
		}),
		protocol.CmdAskDismiss: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireAskInProfile(selected, msg.(*protocol.AskDismissMessage).AskID)
		}),
		protocol.CmdAskFollowUp: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			if d.requireAskInProfile(selected, msg.(*protocol.AskFollowUpMessage).AskID) != nil {
				return errAskForgotten
			}
			return nil
		}),
		protocol.CmdAskDraftSave: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireAskInProfile(selected, msg.(*protocol.AskDraftSaveMessage).AskID)
		}),
		protocol.CmdAskImage: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireAskInProfile(selected, msg.(*protocol.AskImageMessage).AskID)
		}),
		protocol.CmdAskSeedMentions: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireAskInProfile(selected, msg.(*protocol.AskSeedMentionsMessage).AskID)
		}),
		protocol.CmdAsksViewShow: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, protocol.Deref(msg.(*protocol.AsksViewShowMessage).DesktopID))
		}),
		protocol.CmdArtifactComment: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireArtifactInProfile(selected, msg.(*protocol.ArtifactCommentMessage).ArtifactID)
		}),
		protocol.CmdQuickCaptureSend: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireQuickCaptureInProfile(selected, msg)
		}),
		protocol.CmdQuickCaptureGet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireQuickCaptureInProfile(selected, msg)
		}),
		protocol.CmdQuickCaptureList: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireQuickCaptureInProfile(selected, msg)
		}),
		protocol.CmdAttachmentPut: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.AttachmentPutMessage)
			return d.requireClientProfile(selected, protocol.Deref(m.ProfileID))
		}),
		protocol.CmdAttachmentGet: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.AttachmentGetMessage)
			if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(selected, protocol.Deref(m.SourceSessionID)); err != nil {
				return err
			}
			return d.requireAttachmentInProfile(selected, m.AttachmentID)
		}),
		protocol.CmdAttachmentDiscard: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.AttachmentDiscardMessage)
			return d.requireClientProfile(selected, protocol.Deref(m.ProfileID))
		}),
		protocol.CmdViewStart: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.ViewStartMessage).DesktopID)
		}),
		protocol.CmdViewRun: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.ViewRunMessage).DesktopID)
		}),
		protocol.CmdViewAnswer: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.ViewAnswerMessage).DesktopID)
		}),
		protocol.CmdViewSend: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.ViewSendMessage).DesktopID)
		}),
		protocol.CmdViewScriptReport: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.ViewScriptReportMessage)
			if !m.Runs {
				return nil
			}
			return d.requireDesktopInProfile(selected, m.DesktopID)
		}),

		protocol.CmdOpenMarkdown: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireSessionInProfile(selected, protocol.Deref(msg.(*protocol.OpenMarkdownMessage).SessionID))
		}),
		protocol.CmdOpenSeed: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.OpenSeedMessage)
			if err := d.requireClientProfile(selected, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(selected, protocol.Deref(m.SessionID)); err != nil {
				return err
			}
			return d.requireSeedRefInProfile(selected, m.SeedID, true)
		}),
		protocol.CmdSeedDocumentGet:   profileHandlerScoped(),
		protocol.CmdSeedTransition:    profileHandlerScoped(),
		protocol.CmdSeedNote:          profileHandlerScoped(),
		protocol.CmdSeedAuthorization: profileHandlerScoped(),
		protocol.CmdSeedCheck:         profileHandlerScoped(),
		protocol.CmdSeedFileTransfer:  profileHandlerScoped(),
		protocol.CmdSeedFileTarget:    profileHandlerScoped(),
		protocol.CmdSeedResume:        profileHandlerScoped(),
		protocol.CmdSeedSendToChief:   profileHandlerScoped(),
		protocol.CmdSeedWaitEnd:       profileHandlerScoped(),
		protocol.CmdSeedBedSet: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireGardenBedInProfile(selected, protocol.Deref(msg.(*protocol.SeedBedSetMessage).BedID))
		}),
		protocol.CmdGardenBedSave: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireGardenBedInProfile(selected, protocol.Deref(msg.(*protocol.GardenBedSaveMessage).ID))
		}),
		protocol.CmdGardenBedDelete: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireGardenBedInProfile(selected, msg.(*protocol.GardenBedDeleteMessage).ID)
		}),
		protocol.CmdGardenSeedsPage:   profileHandlerScoped(),
		protocol.CmdGardenSearch:      profileHandlerScoped(),
		protocol.CmdGardenSeedsLookup: profileHandlerScoped(),

		protocol.CmdCreateWorktree: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.CreateWorktreeMessage)
			if path := strings.TrimSpace(protocol.Deref(m.Path)); path != "" && d.machineFor(protocol.Deref(m.Host)).IsLocal() {
				return d.requireWorktreeAccessInProfile(selected, path)
			}
			return nil
		}),
		protocol.CmdCreateWorktreeFromBranch: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.CreateWorktreeFromBranchMessage)
			if path := strings.TrimSpace(protocol.Deref(m.Path)); path != "" && d.machineFor(protocol.Deref(m.Host)).IsLocal() {
				return d.requireWorktreeAccessInProfile(selected, path)
			}
			return nil
		}),
		protocol.CmdDeleteWorktree: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			m := msg.(*protocol.DeleteWorktreeMessage)
			return d.requireClientProfile(selected, protocol.Deref(m.Profile))
		}),
		protocol.CmdWorktreeList: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, protocol.Deref(msg.(*protocol.WorktreeListMessage).Profile))
		}),
		protocol.CmdWorktreeKeep: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireWorktreeAccessInProfile(selected, msg.(*protocol.WorktreeKeepMessage).Path)
		}),
		protocol.CmdWorktreeSweepLog:       profileHandlerScoped(),
		protocol.CmdWorktreeRemovalPreview: profileHandlerScoped(),
		protocol.CmdWorktreeRefresh:        profileHandlerScoped(),
		protocol.CmdWorktreeRestore: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, protocol.Deref(msg.(*protocol.WorktreeRestoreMessage).Profile))
		}),
		protocol.CmdWorktreeDiscard: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, protocol.Deref(msg.(*protocol.WorktreeDiscardMessage).Profile))
		}),
		protocol.CmdKeptConversationList: profileHandlerScoped(),
		protocol.CmdKeptConversationKeep: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireKeptConversationInProfile(selected, msg.(*protocol.KeptConversationKeepMessage).SessionID)
		}),
		protocol.CmdKeptConversationForget: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireKeptConversationInProfile(selected, msg.(*protocol.KeptConversationForgetMessage).SessionID)
		}),

		protocol.CmdGetRecentLocations: profileHandlerScoped(),
		protocol.CmdRecentFiles:        profileHandlerScoped(),
		protocol.CmdNotebookBacklinks:  profileHandlerScoped(),
		protocol.CmdFsList:             profileHandlerScoped(),
		protocol.CmdFsRead:             profileHandlerScoped(),
		protocol.CmdFsReadAsset:        profileHandlerScoped(),
		protocol.CmdFsWrite:            profileHandlerScoped(),
		protocol.CmdFsExists:           profileHandlerScoped(),
		protocol.CmdFsExistsMany:       profileHandlerScoped(),
		protocol.CmdFsWatch:            profileHandlerScoped(),
		protocol.CmdFsUnwatch:          profileHandlerScoped(),
		protocol.CmdFsIndex:            profileHandlerScoped(),
		protocol.CmdLiveDocOpen:        profileHandlerScoped(),
		protocol.CmdLiveDocClose:       profileHandlerScoped(),
		protocol.CmdLiveDocOp:          profileHandlerScoped(),
		protocol.CmdLiveDocReview:      profileHandlerScoped(),
		protocol.CmdLiveDocRevert:      profileHandlerScoped(),
		protocol.CmdLiveDocRefine:      profileHandlerScoped(),
		protocol.CmdLiveDocSuggestion:  profileHandlerScoped(),
		protocol.CmdDocumentRefine:     profileHandlerScoped(),
		protocol.CmdDocCollabGet:       profileHandlerScoped(),
		protocol.CmdDocCollabSet: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireCollaboratorsInProfile(selected, msg.(*protocol.DocCollabSetMessage).Collaborators)
		}),
		protocol.CmdDocThreadAct: profileHandlerScoped(),
		protocol.CmdDocBlockOpen: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireSeedRefInProfile(selected, protocol.Deref(msg.(*protocol.DocBlockOpenMessage).SeedID), true)
		}),
		protocol.CmdDocBlockClose:     profileHandlerScoped(),
		protocol.CmdDocBlockOp:        profileHandlerScoped(),
		protocol.CmdDocBlockComment:   profileHandlerScoped(),
		protocol.CmdDocBlockReply:     profileHandlerScoped(),
		protocol.CmdDocConvert:        profileHandlerScoped(),
		protocol.CmdDocCopyToNotebook: profileHandlerScoped(),
		protocol.CmdDocExportMarkdown: profileHandlerScoped(),
		protocol.CmdTileAssetRead:     profileHandlerScoped(),
		protocol.CmdTileDocumentRead:  profileHandlerScoped(),
		protocol.CmdTileDocumentWrite: profileHandlerScoped(),
		protocol.CmdReviewFile:        profileHandlerScoped(),
		protocol.CmdReviewSearch:      profileHandlerScoped(),
		protocol.CmdReviewEdit:        profileHandlerScoped(),
		protocol.CmdCodeNav:           profileHandlerScoped(),
		protocol.CmdCodeNavSetup: profileAuthorizedAndScoped(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.CodeNavSetupMessage).DesktopID)
		}),

		protocol.CmdRestartSharedCodex: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireClientProfile(selected, msg.(*protocol.RestartSharedCodexMessage).ProfileID)
		}),
		protocol.CmdInstallCodexUpdate: profileAuthorized(func(d *Daemon, selected string, msg any) error {
			return d.requireDesktopInProfile(selected, msg.(*protocol.InstallCodexUpdateMessage).DesktopID)
		}),
	}
}

func buildSocketCommandScopes() map[string]commandScopeRule {
	return map[string]commandScopeRule{
		protocol.CmdJoinHome:          globalScope("outpost enrollment is machine-wide"),
		protocol.CmdHomeDialStatus:    globalScope("outpost dial status is machine-wide"),
		protocol.CmdHomeMove:          globalScope("home move is machine/home-wide"),
		protocol.CmdHomeMoveStatus:    globalScope("home move status is machine/home-wide"),
		protocol.CmdHomeMoveRollback:  globalScope("home move rollback is machine/home-wide"),
		protocol.CmdDropOutpostCopy:   globalScope("outpost copy cleanup is machine-wide"),
		protocol.CmdUpdateStatus:      globalScope("daemon update status is home-wide"),
		protocol.CmdStartUpdate:       globalScope("staged daemon update is home-wide"),
		protocol.CmdStageFleet:        globalScope("fleet staging is home-wide"),
		protocol.CmdDeclineUpdate:     globalScope("always refused on Unix socket (app-only)"),
		protocol.CmdCallerSession:     globalScope("returns the caller's own session identity"),
		protocol.CmdQueryPRs:          globalScope("GitHub PRs are home-wide"),
		protocol.CmdMutePR:            globalScope("GitHub PR mute state is home-wide"),
		protocol.CmdMuteRepo:          globalScope("GitHub repo mute state is home-wide"),
		protocol.CmdCollapseRepo:      globalScope("GitHub repo collapse state is home-wide"),
		protocol.CmdQueryRepos:        globalScope("GitHub repos are home-wide"),
		protocol.CmdQueryAuthors:      globalScope("GitHub authors are home-wide"),
		protocol.CmdFetchPRDetails:    globalScope("GitHub PR details are home-wide"),
		protocol.CmdInjectTestPR:      globalScope("test-only PR injection is home-wide"),
		protocol.CmdInjectTestSession: globalScope("test-only session injection"),
		protocol.CmdSenderPair:        globalScope("external sender pairing refuses in-session callers"),
		protocol.CmdSenderSessions:    globalScope("authenticated by paired sender token bound to one profile"),
		protocol.CmdSenderModelCall:   globalScope("authenticated by paired sender token bound to one profile"),
		protocol.CmdQuickCaptureGet:   globalScope("always refused on Unix socket (app-only)"),
		protocol.CmdQuickCaptureList:  globalScope("always refused on Unix socket (app-only)"),

		protocol.CmdDocDefine:      globalScope("plugin docstore rejects owned profile namespaces"),
		protocol.CmdDocUndefine:    globalScope("plugin docstore rejects owned profile namespaces"),
		protocol.CmdDocCollections: profileHandlerScoped(),
		protocol.CmdDocPut:         globalScope("plugin docstore rejects owned profile namespaces"),
		protocol.CmdDocGet:         globalScope("plugin docstore rejects owned profile namespaces"),
		protocol.CmdDocDelete:      globalScope("plugin docstore rejects owned profile namespaces"),
		protocol.CmdDocQuery:       globalScope("plugin docstore rejects owned profile namespaces"),
		protocol.CmdDocCount:       globalScope("plugin docstore rejects owned profile namespaces"),
		protocol.CmdDocSubscribe:   globalScope("plugin docstore rejects owned profile namespaces"),

		protocol.CmdRunCommand: profileAuthorizedAndScoped(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.RunCommandMessage)
			return d.requireClientProfile(callerProfile, protocol.Deref(m.ProfileID))
		}),

		protocol.CmdQuery: profileHandlerScoped(),
		protocol.CmdRecordAnalytics: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireSessionInProfile(callerProfile, protocol.Deref(msg.(*protocol.RecordAnalyticsMessage).SessionID))
		}),
		protocol.CmdDelegate: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.DelegateMessage)
			if err := d.requireClientProfile(callerProfile, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			return d.requireSessionInProfile(callerProfile, protocol.Deref(m.SourceSessionID))
		}),
		protocol.CmdDelegateStatus: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.DelegateStatusMessage)
			if err := d.requireClientProfile(callerProfile, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(callerProfile, protocol.Deref(m.SourceSessionID)); err != nil {
				return err
			}
			return d.requireDelegationOperationInProfile(callerProfile, m.ID)
		}),
		protocol.CmdAskOpen: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.AskOpenMessage)
			if err := d.requireSessionInProfile(callerProfile, m.SessionID); err != nil {
				return err
			}
			return d.requireSeedRefInProfile(callerProfile, protocol.Deref(m.SeedID), false)
		}),
		protocol.CmdAskAmend: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.AskAmendMessage)
			if err := d.requireSessionInProfile(callerProfile, m.SessionID); err != nil {
				return err
			}
			return d.requireAskInProfile(callerProfile, m.AskID)
		}),
		protocol.CmdUnregister: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireSessionInProfile(callerProfile, msg.(*protocol.UnregisterMessage).ID)
		}),
		protocol.CmdState: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireTerminalInProfile(callerProfile, msg.(*protocol.StateMessage).ID)
		}),
		protocol.CmdStop: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireTerminalInProfile(callerProfile, msg.(*protocol.StopMessage).ID)
		}),
		protocol.CmdFilesEdited: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireTerminalInProfile(callerProfile, msg.(*protocol.FilesEditedMessage).ID)
		}),
		protocol.CmdBackgroundTaskStarted: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireTerminalInProfile(callerProfile, msg.(*protocol.BackgroundTaskStartedMessage).ID)
		}),
		protocol.CmdPullRequestCreated: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.PullRequestCreatedMessage)
			if err := d.requireSessionInProfile(callerProfile, m.ID); err != nil {
				return profiles.Errorf(profiles.CodeNotFound, "unknown session %s", protocol.TrimID(m.ID))
			}
			if err := d.requireTerminalInProfile(callerProfile, protocol.Deref(m.TerminalID)); err != nil {
				return profiles.Errorf(profiles.CodeNotFound, "unknown session %s", protocol.TrimID(m.ID))
			}
			return nil
		}),
		protocol.CmdHookNotification: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireTerminalInProfile(callerProfile, msg.(*protocol.HookNotificationMessage).ID)
		}),
		protocol.CmdHookStopFailure: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireTerminalInProfile(callerProfile, msg.(*protocol.HookStopFailureMessage).ID)
		}),
		protocol.CmdHookCompaction: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireTerminalInProfile(callerProfile, msg.(*protocol.HookCompactionMessage).ID)
		}),
		protocol.CmdSetSessionResumeID: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireTerminalInProfile(callerProfile, msg.(*protocol.SetSessionResumeIDMessage).ID)
		}),
		protocol.CmdSessionList: profileAuthorizedAndScoped(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireClientProfile(callerProfile, protocol.Deref(msg.(*protocol.SessionListMessage).ProfileID))
		}),
		protocol.CmdSessionShow: profileAuthorizedAndScoped(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireSessionInProfile(callerProfile, msg.(*protocol.SessionShowMessage).SessionID)
		}),
		protocol.CmdSessionReopen: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireSessionInProfile(callerProfile, msg.(*protocol.SessionReopenMessage).SessionID)
		}),
		protocol.CmdUpdateRequest: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.UpdateRequestMessage)
			if err := d.requireClientProfile(callerProfile, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			return d.requireSessionInProfile(callerProfile, protocol.SessionID(protocol.Deref(m.CallerSessionID)))
		}),
		protocol.CmdSetSessionPriority: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireSessionInProfile(callerProfile, msg.(*protocol.SetSessionPriorityMessage).SessionID)
		}),
		protocol.CmdSetSessionContextWindowCap: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireSessionInProfile(callerProfile, msg.(*protocol.SetSessionContextWindowCapMessage).SessionID)
		}),
		protocol.CmdSnoozeTurn: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.SnoozeTurnMessage)
			if err := d.requireSessionInProfile(callerProfile, protocol.Deref(m.CallerSessionID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(callerProfile, m.SessionID); err != nil {
				return profiles.Errorf(profiles.CodeNotFound, "unknown live session %s", protocol.TrimID(m.SessionID))
			}
			return nil
		}),
		protocol.CmdWakeTurn: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.WakeTurnMessage)
			if err := d.requireSessionInProfile(callerProfile, protocol.Deref(m.CallerSessionID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(callerProfile, m.SessionID); err != nil {
				return profiles.Errorf(profiles.CodeNotFound, "unknown live session %s", protocol.TrimID(m.SessionID))
			}
			return nil
		}),
		protocol.CmdRenameSession: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireSessionInProfile(callerProfile, msg.(*protocol.RenameSessionMessage).SessionID)
		}),
		protocol.CmdQuickCaptureSend: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireQuickCaptureInProfile(callerProfile, msg)
		}),
		protocol.CmdAttachmentPut: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireClientProfile(callerProfile, protocol.Deref(msg.(*protocol.AttachmentPutMessage).ProfileID))
		}),
		protocol.CmdAttachmentGet: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.AttachmentGetMessage)
			if err := d.requireClientProfile(callerProfile, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(callerProfile, protocol.Deref(m.SourceSessionID)); err != nil {
				return err
			}
			return d.requireAttachmentInProfile(callerProfile, m.AttachmentID)
		}),
		protocol.CmdAttachmentDiscard: profileAuthorizedAndScoped(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.AttachmentDiscardMessage)
			return d.requireClientProfile(callerProfile, protocol.Deref(m.ProfileID))
		}),
		protocol.CmdSenderList: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireClientProfile(callerProfile, protocol.Deref(msg.(*protocol.SenderListMessage).ProfileID))
		}),
		protocol.CmdSenderUnpair: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireClientProfile(callerProfile, protocol.Deref(msg.(*protocol.SenderUnpairMessage).ProfileID))
		}),
		protocol.CmdModelCallLog: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireClientProfile(callerProfile, protocol.Deref(msg.(*protocol.ModelCallLogMessage).ProfileID))
		}),
		protocol.CmdModelCosts: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireClientProfile(callerProfile, protocol.Deref(msg.(*protocol.ModelCostsMessage).ProfileID))
		}),
		protocol.CmdSeedFileTransfer:  profileHandlerScoped(),
		protocol.CmdSeedAuthorization: profileHandlerScoped(),
		protocol.CmdSeedTransition:    profileHandlerScoped(),
		protocol.CmdSeedNote:          profileHandlerScoped(),
		protocol.CmdSeedCheck:         profileHandlerScoped(),
		protocol.CmdSeedSendToChief:   profileHandlerScoped(),
		protocol.CmdCrewCharterGet: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.CrewCharterGetMessage)
			return d.requireCrewRequestInProfile(callerProfile, m.ProfileID, m.SourceSessionID, m.Member)
		}),
		protocol.CmdCrewCharterSet: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.CrewCharterSetMessage)
			return d.requireCrewRequestInProfile(callerProfile, m.ProfileID, m.SourceSessionID, m.Member)
		}),
		protocol.CmdCrewHandoffsGet: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.CrewHandoffsGetMessage)
			return d.requireCrewRequestInProfile(callerProfile, m.ProfileID, m.SourceSessionID, m.Member)
		}),
		protocol.CmdCrewHandoffGet: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.CrewHandoffGetMessage)
			return d.requireCrewRequestInProfile(callerProfile, m.ProfileID, m.SourceSessionID, m.Member)
		}),
		protocol.CmdOpenMarkdown: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireSessionInProfile(callerProfile, protocol.Deref(msg.(*protocol.OpenMarkdownMessage).SessionID))
		}),
		protocol.CmdOpenSeed: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.OpenSeedMessage)
			if err := d.requireClientProfile(callerProfile, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			if err := d.requireSessionInProfile(callerProfile, protocol.Deref(m.SessionID)); err != nil {
				return err
			}
			return d.requireSeedRefInProfile(callerProfile, m.SeedID, true)
		}),
		protocol.CmdOpenSentFiles: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.OpenSentFilesMessage)
			if err := d.requireSessionInProfile(callerProfile, protocol.Deref(m.SessionID)); err != nil {
				return err
			}
			return d.requireTerminalInProfile(callerProfile, protocol.Deref(m.TerminalID))
		}),
		protocol.CmdCreateWorktree: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.CreateWorktreeMessage)
			if path := strings.TrimSpace(protocol.Deref(m.Path)); path != "" && d.machineFor(protocol.Deref(m.Host)).IsLocal() {
				return d.requireWorktreeAccessInProfile(callerProfile, path)
			}
			return nil
		}),
		protocol.CmdDeleteWorktree: profileAuthorizedAndScoped(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireClientProfile(callerProfile, protocol.Deref(msg.(*protocol.DeleteWorktreeMessage).Profile))
		}),
		protocol.CmdKeptConversationList: profileHandlerScoped(),
		protocol.CmdKeptConversationKeep: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireKeptConversationInProfile(callerProfile, msg.(*protocol.KeptConversationKeepMessage).SessionID)
		}),
		protocol.CmdKeptConversationForget: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireKeptConversationInProfile(callerProfile, msg.(*protocol.KeptConversationForgetMessage).SessionID)
		}),
		protocol.CmdWorktreeList: profileAuthorizedAndScoped(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireClientProfile(callerProfile, protocol.Deref(msg.(*protocol.WorktreeListMessage).Profile))
		}),
		protocol.CmdWorktreeKeep: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireWorktreeAccessInProfile(callerProfile, msg.(*protocol.WorktreeKeepMessage).Path)
		}),
		protocol.CmdWorktreeSweepLog:       profileHandlerScoped(),
		protocol.CmdWorktreeRemovalPreview: profileHandlerScoped(),
		protocol.CmdWorktreeRestore: profileAuthorizedAndScoped(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireClientProfile(callerProfile, protocol.Deref(msg.(*protocol.WorktreeRestoreMessage).Profile))
		}),
		protocol.CmdWorktreeDiscard: profileAuthorizedAndScoped(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireClientProfile(callerProfile, protocol.Deref(msg.(*protocol.WorktreeDiscardMessage).Profile))
		}),
		protocol.CmdWorktreeRefresh: profileHandlerScoped(),
		protocol.CmdSurfaceStream: profileAuthorizedAndScoped(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.SurfaceStreamMessage)
			if err := d.requireClientProfile(callerProfile, protocol.Deref(m.ProfileID)); err != nil {
				return err
			}
			return d.requireSessionInProfile(callerProfile, protocol.Deref(m.SessionID))
		}),

		protocol.CmdCodexStatus: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.CodexStatusMessage)
			if err := d.requireClientProfile(callerProfile, protocol.Deref(m.Profile)); err != nil {
				return err
			}
			return d.requireSessionInProfile(callerProfile, protocol.Deref(m.CallerSessionID))
		}),
		protocol.CmdCodexMachines: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			m := msg.(*protocol.CodexMachinesMessage)
			if err := d.requireClientProfile(callerProfile, protocol.Deref(m.Profile)); err != nil {
				return err
			}
			return d.requireSessionInProfile(callerProfile, protocol.Deref(m.CallerSessionID))
		}),
		protocol.CmdCodexMachine: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireClientProfile(callerProfile, msg.(*protocol.CodexMachineMessage).ProfileID)
		}),
		protocol.CmdRestartSharedCodex: profileAuthorized(func(d *Daemon, callerProfile string, msg any) error {
			return d.requireClientProfile(callerProfile, msg.(*protocol.RestartSharedCodexMessage).ProfileID)
		}),
	}
}

func (d *Daemon) authorizeWSCommand(client *wsClient, cmd string, msg any) error {
	rule, ok := wsCommandScopeTable()[cmd]
	if !ok {
		return profiles.Errorf(profiles.CodeCrossProfile, "command %q has no registered profile scope", cmd)
	}
	if rule.scope == scopeGlobal {
		return nil
	}
	if client.machineLink || d.enrollmentStatus().IsOutpost() {
		return nil
	}
	selected := client.selectedProfile()
	if selected == "" {
		return profiles.Errorf(profiles.CodeCrossProfile, "command %q requires a selected profile", cmd)
	}
	if rule.authorize != nil {
		return rule.authorize(d, selected, msg)
	}
	return nil
}

func (d *Daemon) authorizeSocketCommand(callerProfile, cmd string, msg any) error {
	rule, ok := socketCommandScopeTable()[cmd]
	if !ok {
		return profiles.Errorf(profiles.CodeCrossProfile, "command %q has no registered profile scope", cmd)
	}
	if rule.scope == scopeGlobal {
		return nil
	}
	if d.enrollmentStatus().IsOutpost() {
		return nil
	}
	effectiveProfile := strings.TrimSpace(callerProfile)
	if effectiveProfile == "" {
		effectiveProfile = d.socketMessageCallerProfile(msg)
	}
	if effectiveProfile == "" {
		return nil
	}
	if rule.authorize != nil {
		return rule.authorize(d, effectiveProfile, msg)
	}
	return nil
}

func (d *Daemon) socketMessageCallerProfile(msg any) string {
	switch m := msg.(type) {
	case *protocol.DelegateMessage:
		return d.sessionProfileOwner(protocol.Deref(m.SourceSessionID))
	case *protocol.DelegateStatusMessage:
		return d.sessionProfileOwner(protocol.Deref(m.SourceSessionID))
	case *protocol.SnoozeTurnMessage:
		return d.sessionProfileOwner(protocol.Deref(m.CallerSessionID))
	case *protocol.WakeTurnMessage:
		return d.sessionProfileOwner(protocol.Deref(m.CallerSessionID))
	case *protocol.UpdateRequestMessage:
		return d.sessionProfileOwner(protocol.SessionID(protocol.Deref(m.CallerSessionID)))
	case *protocol.CrewCharterGetMessage:
		return d.sessionProfileOwner(protocol.Deref(m.SourceSessionID))
	case *protocol.CrewCharterSetMessage:
		return d.sessionProfileOwner(protocol.Deref(m.SourceSessionID))
	case *protocol.CrewHandoffsGetMessage:
		return d.sessionProfileOwner(protocol.Deref(m.SourceSessionID))
	case *protocol.CrewHandoffGetMessage:
		return d.sessionProfileOwner(protocol.Deref(m.SourceSessionID))
	case *protocol.AttachmentGetMessage:
		return d.sessionProfileOwner(protocol.Deref(m.SourceSessionID))
	case *protocol.CodexStatusMessage:
		return d.sessionProfileOwner(protocol.Deref(m.CallerSessionID))
	case *protocol.CodexMachinesMessage:
		return d.sessionProfileOwner(protocol.Deref(m.CallerSessionID))
	}
	return ""
}

func (d *Daemon) requireClientProfile(selected, requested string) error {
	requested = strings.TrimSpace(requested)
	if requested == "" || requested == selected {
		return nil
	}
	if d.store != nil {
		if profile, err := d.store.GetProfile(selected); err == nil && !profile.Deleted() && strings.EqualFold(profile.Name, requested) {
			return nil
		}
	}
	return profiles.Errorf(profiles.CodeCrossProfile, "request targets profile %q; client belongs to profile %q", requested, selected)
}

func (d *Daemon) sessionProfileOwner(id protocol.SessionID) string {
	id = protocol.TrimID(id)
	if id == "" || d.store == nil {
		return ""
	}
	if session := d.store.Get(id); session != nil {
		return session.ProfileID
	}
	if profileID, err := d.store.SessionProfileID(id); err == nil {
		return profileID
	}
	return ""
}

func (d *Daemon) isMoveCheckSession(id protocol.SessionID) bool {
	id = protocol.TrimID(id)
	return id != "" && d.terminals().hasMoveCheckSession(id)
}

func (d *Daemon) isMoveCheckTerminal(t harness.TerminalID) bool {
	t = protocol.TrimID(t)
	return t != "" && d.terminals().isMoveCheck(t)
}

func (d *Daemon) requireSessionInProfile(selected string, id protocol.SessionID) error {
	id = protocol.TrimID(id)
	if id == "" {
		return nil
	}
	if d.isMoveCheckSession(id) {
		return nil
	}
	owner := d.sessionProfileOwner(id)
	if owner == "" {
		if match, err := d.resolveSession(string(id), ""); err == nil {
			owner = match.ProfileID()
		}
	}
	if owner == "" || owner == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeCrossProfile, "session %s belongs to another profile", id)
}

func (d *Daemon) requireChatInProfile(selected string, id protocol.SessionID) error {
	if err := d.requireSessionInProfile(selected, id); err != nil {
		return harness.NoChat(id)
	}
	return nil
}

func (d *Daemon) terminalSessionOwner(id protocol.TerminalID) protocol.SessionID {
	id = protocol.TrimID(id)
	if id == "" {
		return ""
	}
	sessionID := d.terminals().owner(harness.TerminalID(id))
	if sessionID == "" {
		sessionID = d.sessionInTerminal(id)
	}
	if sessionID == "" {
		sessionID = protocol.SessionID(id)
	}
	return sessionID
}

func (d *Daemon) requireTerminalInProfile(selected string, id protocol.TerminalID) error {
	id = protocol.TrimID(id)
	if id == "" {
		return nil
	}
	if d.isMoveCheckTerminal(harness.TerminalID(id)) {
		return nil
	}
	return d.requireSessionInProfile(selected, d.terminalSessionOwner(id))
}

func (d *Daemon) requireTileInProfile(selected, tileID string) error {
	tileID = strings.TrimSpace(tileID)
	if tileID == "" || selected == "" || d.store == nil {
		return nil
	}
	profileID, err := d.store.TileProfileID(tileID)
	if err != nil {
		return err
	}
	if profileID != "" && profileID != selected {
		return profiles.Errorf(profiles.CodeCrossProfile, "tile %s belongs to another profile", tileID)
	}
	return nil
}

func (d *Daemon) requireDesktopInProfile(selected, desktopID string) error {
	desktopID = strings.TrimSpace(desktopID)
	if desktopID == "" || d.store == nil {
		return nil
	}
	desktop, err := d.store.GetDesktop(desktopID)
	if err != nil {
		return nil
	}
	if desktop.ProfileID == "" || desktop.ProfileID == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeCrossProfile, "desktop %s belongs to profile %q, not profile %q", desktopID, desktop.ProfileID, selected)
}

func (d *Daemon) requireAskInProfile(selected, askID string) error {
	askID = strings.TrimSpace(askID)
	if askID == "" || d.store == nil {
		return nil
	}
	stored, err := d.store.GetAsk(askID)
	if err != nil {
		return nil
	}
	shown, err := d.readAsk(stored)
	if err != nil {
		return nil
	}
	if askShownIn(selected, shown.profileID) {
		return nil
	}
	return profiles.Errorf(profiles.CodeNotFound, "ask %s not found", askID)
}

func (d *Daemon) requireCrewRequestInProfile(selected string, profileID *string, sourceSessionID *protocol.SessionID, memberRef string) error {
	if err := d.requireClientProfile(selected, protocol.Deref(profileID)); err != nil {
		return err
	}
	if err := d.requireSessionInProfile(selected, protocol.Deref(sourceSessionID)); err != nil {
		return err
	}
	memberRef = strings.TrimSpace(memberRef)
	if memberRef == "" {
		return nil
	}
	if _, found, err := d.crewMemberIn(selected, memberRef); err == nil && found {
		return nil
	}
	if member, found := d.crewMemberKeyed(memberRef); found && member.ProfileID != "" && member.ProfileID != selected {
		profileName := selected
		if profile, err := d.store.GetProfile(selected); err == nil && profile.Name != "" {
			profileName = profile.Name
		}
		return protocol.Refuse(protocol.RefusalNotFound, "no crew member named %q in profile %q; {attn crew list} names the roster", memberRef, profileName)
	}
	return nil
}

func (d *Daemon) requireAutomationInProfile(selected string, definitionID int) error {
	if definitionID == 0 || d.store == nil {
		return nil
	}
	definition, err := d.store.GetAutomationDefinition(definitionID)
	if err != nil || definition == nil {
		return nil
	}
	if definition.ProfileID == "" || definition.ProfileID == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeNotFound, "automation %d not found", definitionID)
}

func (d *Daemon) requireHomePathInProfile(selected string, msg *protocol.HomePathSetMessage) error {
	switch msg.Record {
	case store.HomeBoundCrew:
		member, _, err := d.crewMember(msg.ID)
		if err != nil {
			return nil
		}
		if member.ProfileID != "" && member.ProfileID != selected {
			return profiles.Errorf(profiles.CodeCrossProfile, "crew member %s belongs to profile %q, not profile %q", msg.ID, member.ProfileID, selected)
		}
	case store.HomeBoundAutomation:
		id, err := strconv.Atoi(msg.ID)
		if err != nil {
			return nil
		}
		return d.requireAutomationInProfile(selected, id)
	}
	return nil
}

func (d *Daemon) requireLaunchDesktopInProfile(selected, kind, itemID string, setting *protocol.LaunchDesktopSetting) error {
	if setting != nil {
		if err := d.requireDesktopInProfile(selected, protocol.Deref(setting.DesktopID)); err != nil {
			return err
		}
	}
	itemID = strings.TrimSpace(itemID)
	if itemID == "" || d.store == nil {
		return nil
	}
	item, err := d.store.LaunchDesktopItem(kind, itemID)
	if err != nil {
		return nil
	}
	if item.ProfileID == "" || item.ProfileID == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeCrossProfile, "%s %s belongs to profile %q, not profile %q", kind, itemID, item.ProfileID, selected)
}

func (d *Daemon) requireWorktreeAccessInProfile(selected, path string) error {
	if strings.TrimSpace(path) == "" {
		return nil
	}
	if d.worktreeAccessFor(d.life.Context(), selected).allows("", path) {
		return nil
	}
	return profiles.Errorf(profiles.CodeCrossProfile, "worktree %s belongs to another profile", path)
}

func (d *Daemon) requireKeptConversationInProfile(selected, ref string) error {
	ref = strings.TrimSpace(ref)
	if ref == "" || d.store == nil {
		return nil
	}
	trimmed := ref
	for _, prefix := range []string{"session:", "conversation:"} {
		if after, ok := strings.CutPrefix(trimmed, prefix); ok {
			trimmed = after
			break
		}
	}
	entries, err := d.store.ConversationSessions(trimmed)
	if err != nil || len(entries) == 0 {
		if err := d.requireSessionInProfile(selected, protocol.SessionID(trimmed)); err != nil {
			return err
		}
		if match, err := d.resolveSession(trimmed, ""); err == nil {
			return d.requireSessionInProfile(selected, match.ID())
		}
		return nil
	}
	hasOther := false
	for _, entry := range entries {
		if entry.ProfileID == selected || entry.ProfileID == "" {
			return nil
		}
		hasOther = true
	}
	if hasOther {
		return profiles.Errorf(profiles.CodeCrossProfile, "conversation %s belongs to another profile", ref)
	}
	return nil
}

func (d *Daemon) requireTaskInProfile(selected, taskID string) error {
	taskID = strings.TrimSpace(taskID)
	if taskID == "" {
		return nil
	}
	runner := d.jobQueueRef()
	if runner == nil {
		return nil
	}
	job, err := runner.Get(taskID)
	if err != nil || job == nil {
		return nil
	}
	if d.jobVisibleToProfile(job, selected) {
		return nil
	}
	return profiles.Errorf(profiles.CodeCrossProfile, "task %s belongs to another profile", taskID)
}

func (d *Daemon) requireArtifactInProfile(selected, artifactID string) error {
	artifactID = strings.TrimSpace(artifactID)
	if artifactID == "" || d.store == nil {
		return nil
	}
	artifact, err := d.store.Artifact(artifactID)
	if err != nil {
		return nil
	}
	if artifact.ProfileID == "" || artifact.ProfileID == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeNotFound, "no artifact %s", artifactID)
}

func (d *Daemon) requireAttachmentInProfile(selected, attachmentID string) error {
	attachmentID = strings.TrimSpace(attachmentID)
	if attachmentID == "" || d.store == nil {
		return nil
	}
	att, err := d.store.Attachment(attachmentID)
	if err != nil || att == nil {
		return nil
	}
	if att.ProfileID == "" || att.ProfileID == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeCrossProfile, "attachment %s belongs to another profile", attachmentID)
}

func (d *Daemon) requireDelegationOperationInProfile(selected, opID string) error {
	opID = strings.TrimSpace(opID)
	if opID == "" || d.store == nil {
		return nil
	}
	rec, err := d.store.GetDelegationOperation(opID)
	if err != nil || rec == nil {
		return nil
	}
	var req protocol.DelegateMessage
	_ = json.Unmarshal([]byte(rec.RequestJSON), &req)
	owner := strings.TrimSpace(protocol.Deref(req.ProfileID))
	if owner == "" {
		owner = d.sessionProfileOwner(rec.Operation.SessionID)
	}
	if owner == "" || owner == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeCrossProfile, "delegation %s belongs to another profile", opID)
}

func (d *Daemon) requireVentInProfile(selected, ventID string) error {
	ventID = strings.TrimSpace(ventID)
	if ventID == "" || d.store == nil {
		return nil
	}
	vent, err := d.store.Vent(ventID)
	if err != nil {
		return nil
	}
	if vent.ProfileID == "" || vent.ProfileID == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeNotFound, "no vent %s", ventID)
}

func (d *Daemon) requireNotificationInProfile(selected, notificationID string) error {
	notificationID = strings.TrimSpace(notificationID)
	if notificationID == "" || d.store == nil {
		return nil
	}
	rec, err := d.store.GetNotification(notificationID)
	if err != nil || rec == nil {
		return nil
	}
	if rec.ProfileID == "" || rec.ProfileID == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeNotFound, "notification %s not found", notificationID)
}

func (d *Daemon) requireApprovalRuleInProfile(selected, ruleID string) error {
	ruleID = strings.TrimSpace(ruleID)
	if ruleID == "" || d.store == nil {
		return nil
	}
	owner, found, err := d.store.ApprovalRuleProfile(ruleID)
	if err != nil || !found || owner == "" || owner == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeCrossProfile, "approval rule %s belongs to another profile", ruleID)
}

func (d *Daemon) requireBotInProfile(selected, botRef string) error {
	botRef = strings.TrimSpace(botRef)
	if botRef == "" || d.store == nil {
		return nil
	}
	bots, err := d.store.AllBots()
	if err != nil {
		return nil
	}
	for _, b := range bots {
		if b.ProfileID == selected && (b.ID == botRef || strings.EqualFold(b.Name, botRef)) {
			return nil
		}
	}
	for _, b := range bots {
		if b.ID == botRef && b.ProfileID != "" && b.ProfileID != selected {
			return profiles.Errorf(profiles.CodeCrossProfile, "bot %s belongs to another profile", botRef)
		}
	}
	return nil
}

func (d *Daemon) requireUpdateRequestInProfile(selected, requestID string) error {
	requestID = strings.TrimSpace(requestID)
	if requestID == "" || d.store == nil {
		return nil
	}
	pending, err := d.store.PendingUpdateRequests()
	if err != nil {
		return nil
	}
	idx := slices.IndexFunc(pending, func(r store.UpdateRequest) bool { return r.ID == requestID })
	if idx < 0 || pending[idx].ProfileID == "" || pending[idx].ProfileID == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeCrossProfile, "update request %s belongs to another profile", requestID)
}

func (d *Daemon) requireGardenBedInProfile(selected, bedID string) error {
	bedID = strings.TrimSpace(bedID)
	if bedID == "" || d.store == nil {
		return nil
	}
	beds, err := d.rememberedGardenBeds()
	if err != nil {
		return nil
	}
	bed, ok := beds.byID[bedID]
	if !ok || bed.ProfileID == "" || bed.ProfileID == selected {
		return nil
	}
	return profiles.Errorf(profiles.CodeNotFound, "bed %s not found", bedID)
}

func (d *Daemon) requireSeedRefInProfile(selected, seedRef string, archive bool) error {
	seedRef = strings.TrimSpace(seedRef)
	if seedRef == "" || garden.ValidateID(seedRef) != nil {
		return nil
	}
	if _, _, err := d.readSeed(seedRef); err != nil {
		return nil
	}
	return d.requireSeedInProfile(seedRef, selected, archive)
}

func (d *Daemon) requireQuickCaptureInProfile(selected string, msg any) error {
	scope := scopeOf(msg)
	if err := d.requireClientProfile(selected, scope.profileID); err != nil {
		return err
	}
	if err := d.requireSessionInProfile(selected, scope.sourceSessionID); err != nil {
		return err
	}
	if send, ok := msg.(*protocol.QuickCaptureSendMessage); ok {
		if err := d.requireSessionInProfile(selected, protocol.Deref(send.Mailbox.SessionID)); err != nil {
			return err
		}
		if member := strings.TrimSpace(protocol.Deref(send.Mailbox.MemberID)); member != "" {
			if err := d.requireCrewRequestInProfile(selected, nil, nil, member); err != nil {
				return err
			}
		}
	}
	return nil
}

func (d *Daemon) requireSupportTerminalsInProfile(selected string, runtimeIDs []protocol.TerminalID) error {
	for _, id := range runtimeIDs {
		if err := d.requireTerminalInProfile(selected, id); err != nil {
			return err
		}
	}
	return nil
}

func (d *Daemon) requireCollaboratorsInProfile(selected string, collaborators []protocol.SessionID) error {
	for _, sid := range collaborators {
		if err := d.requireSessionInProfile(selected, sid); err != nil {
			return err
		}
	}
	return nil
}

func (d *Daemon) sendWSProfileRefusal(client *wsClient, cmd string, msg any, err error) {
	reason := err.Error()
	code := protocol.ProfileErrorCodeCrossProfile
	var profileErr *profiles.Error
	if errors.As(err, &profileErr) {
		code = protocol.ProfileErrorCode(profileErr.Code)
	}
	switch m := msg.(type) {
	case *protocol.DesktopCreateMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopSetOrderMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopSetCurrentMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopResetHomeMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopCloseMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopRenameMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopReorderMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopSetActivePaneMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopShowSessionMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopShowLeafMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopMoveLeafMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopRemoveLeafMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopCloseTileMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopSetSplitRatioMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopMoveInStackMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopSetAccordionMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopSetWantedColsMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopSetNarrowestColsMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopPopOutLeafMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopBringBackLeafMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopDockTileMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.DesktopUpdateTileMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.ForkOfferOpenMessage:
		d.sendProfileActionRefusal(client, cmd, m.RequestID, code, reason)
	case *protocol.LaunchDesktopGetMessage:
		d.sendToClient(client, protocol.LaunchDesktopResultMessage{Event: protocol.EventLaunchDesktopResult, Action: cmd, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.LaunchDesktopSetMessage:
		d.sendToClient(client, protocol.LaunchDesktopResultMessage{Event: protocol.EventLaunchDesktopResult, Action: cmd, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.HomePathSetMessage:
		d.sendToClient(client, protocol.HomePathSetResultMessage{Event: protocol.EventHomePathSetResult, RequestID: m.RequestID, Success: false, Error: protocol.Ptr(reason)})
	case *protocol.HomeFixMessage:
		d.sendToClient(client, protocol.HomeFixResultMessage{Event: protocol.EventHomeFixResult, RequestID: m.RequestID, Success: false, Error: protocol.Ptr(reason)})
	case *protocol.AgentCatalogMessage:
		d.sendToClient(client, protocol.AgentCatalogResultMessage{Event: protocol.EventAgentCatalogResult, RequestID: m.RequestID, Host: m.Host, Error: protocol.Ptr(reason)})
	case *protocol.GetSettingsMessage:
		selected := client.selectedProfile()
		d.sendToClient(client, &protocol.SettingsUpdatedMessage{
			Event:     protocol.EventSettingsUpdated,
			RequestID: m.RequestID,
			Success:   protocol.Ptr(false),
			Error:     protocol.Ptr(reason),
			Settings:  d.settingsSnapshot(selected),
			ProfileID: protocol.Ptr(selected),
		})
	case *protocol.SetSettingMessage:
		selected := client.selectedProfile()
		d.sendToClient(client, &protocol.SettingsUpdatedMessage{
			Event:      protocol.EventSettingsUpdated,
			RequestID:  m.RequestID,
			ChangedKey: protocol.Ptr(m.Key),
			Success:    protocol.Ptr(false),
			Error:      protocol.Ptr(reason),
			Settings:   d.settingsSnapshot(selected),
			ProfileID:  protocol.Ptr(selected),
		})
	case *protocol.PhonePairBeginMessage:
		d.sendToClient(client, protocol.PhonePairBeginResultMessage{Event: protocol.EventPhonePairBeginResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.PhonePairCancelMessage:
		d.sendToClient(client, protocol.PhonePairCancelResultMessage{Event: protocol.EventPhonePairCancelResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.PhonePairingRevokeMessage:
		d.sendToClient(client, protocol.PhonePairingRevokeResultMessage{Event: protocol.EventPhonePairingRevokeResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.PhonePairingPushPrefsSetMessage:
		d.sendToClient(client, protocol.PhonePairingPushPrefsSetResultMessage{Event: protocol.EventPhonePairingPushPrefsSetResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.SessionPushBellSetMessage:
		d.sendToClient(client, protocol.SessionPushBellSetResultMessage{Event: protocol.EventSessionPushBellSetResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.SessionPushBellClearMessage:
		d.sendToClient(client, protocol.SessionPushBellClearResultMessage{Event: protocol.EventSessionPushBellClearResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.SenderUnpairMessage:
		d.sendToClient(client, protocol.SenderUnpairResultMessage{Event: protocol.EventSenderUnpairResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.ModelCostsMessage:
		d.sendToClient(client, &protocol.WebSocketEvent{Event: protocol.EventModelCostsResult, RequestID: m.RequestID, Success: protocol.Ptr(false), Error: protocol.Ptr(reason)})
	case *protocol.SessionListMessage:
		d.sendToClient(client, protocol.SessionListResultMessage{Event: protocol.EventSessionListResult, RequestID: protocol.Deref(m.RequestID), Success: false, Error: protocol.Ptr(reason)})
	case *protocol.SessionShowMessage:
		d.sendToClient(client, protocol.SessionShowResultMessage{Event: protocol.EventSessionShowResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.SessionReopenMessage:
		d.sendToClient(client, protocol.SessionReopenResultMessage{Event: protocol.EventSessionReopenResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.SpawnSessionMessage:
		d.sendSpawnFailure(client, m.ID, err)
	case *protocol.RetryLaunchMessage:
		d.sendToClient(client, &protocol.RetryLaunchResultMessage{Event: protocol.EventRetryLaunchResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.UnregisterMessage:
		if !d.answerCommand(client, m.RequestID, err) {
			d.sendCommandError(client, cmd, reason)
		}
		d.answerSessionClose(client, m.ID, err)
	case *protocol.ReloadSessionMessage:
		d.sendToClient(client, protocol.ReloadSessionResultMessage{Event: protocol.EventReloadSessionResult, ID: m.ID, Error: protocol.Ptr(reason)})
		d.answerCommand(client, m.RequestID, err)
	case *protocol.RenameSessionMessage:
		d.sendRenameResult(client, cmd, protocol.TrimID(m.SessionID), err)
		d.answerCommand(client, m.RequestID, err)
	case *protocol.SetSessionContextWindowCapMessage:
		d.sendToClient(client, protocol.SessionContextWindowCapResultMessage{Event: protocol.EventSessionContextWindowCapResult, SessionID: m.SessionID, Cap: m.Cap, Error: protocol.Ptr(reason)})
	case *protocol.SetSessionRoutingMessage:
		d.sendToClient(client, routingResult(m.RequestID, err))
	case *protocol.SetSessionPriorityMessage:
		if !d.answerCommand(client, m.RequestID, err) {
			d.sendCommandError(client, cmd, reason)
		}
	case *protocol.SettleTurnMessage:
		if !d.answerCommand(client, m.RequestID, err) {
			d.sendCommandError(client, cmd, reason)
		}
	case *protocol.SnoozeTurnMessage:
		if !d.answerCommand(client, m.RequestID, err) {
			d.sendCommandError(client, cmd, reason)
		}
	case *protocol.WakeTurnMessage:
		if !d.answerCommand(client, m.RequestID, err) {
			d.sendCommandError(client, cmd, reason)
		}
	case *protocol.WaitSessionMessage:
		if !d.answerCommand(client, m.RequestID, err) {
			d.sendCommandError(client, cmd, reason)
		}
	case *protocol.CancelCountdownMessage:
		if !d.answerCommand(client, m.RequestID, err) {
			d.sendCommandError(client, cmd, reason)
		}
	case *protocol.AttachSessionMessage:
		d.sendToClient(client, protocol.AttachResultMessage{Event: protocol.EventAttachResult, ID: m.ID, Error: protocol.Ptr(reason)})
	case *protocol.GetScreenSnapshotMessage:
		d.sendToClient(client, protocol.GetScreenSnapshotResultMessage{Event: protocol.EventGetScreenSnapshotResult, ID: m.ID, Error: protocol.Ptr(reason)})
	case *protocol.GetKittyImageMessage:
		d.sendKittyImageFailure(client, m.ID, m.ImageID, reason)
	case *protocol.TerminalReadTextMessage:
		d.sendToClient(client, protocol.TerminalReadTextResultMessage{Event: protocol.EventTerminalReadTextResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.PtyInputMessage:
		d.sendTerminalRefusal(client, cmd, m.ID, err)
	case *protocol.PtyResizeMessage:
		d.sendTerminalRefusal(client, cmd, m.ID, err)
	case *protocol.SessionMessagesGetMessage:
		d.sendToClient(client, protocol.SessionMessagesGetResultMessage{
			Event: protocol.EventSessionMessagesGetResult, RequestID: m.RequestID, SessionID: protocol.TrimID(m.SessionID),
			Messages: []protocol.SessionMessage{}, Status: protocol.SessionMessageWindowStatusUnavailable, Error: protocol.Ptr(reason),
		})
	case *protocol.SessionAnnotationsGetMessage:
		d.sendToClient(client, protocol.SessionAnnotationsGetResultMessage{
			Event: protocol.EventSessionAnnotationsGetResult, RequestID: m.RequestID, SessionID: m.SessionID,
			Annotations: []protocol.SessionAnnotation{}, Error: protocol.Ptr(reason),
		})
	case *protocol.SessionAnnotationsSaveMessage:
		d.sendToClient(client, protocol.SessionAnnotationsSaveResultMessage{
			Event: protocol.EventSessionAnnotationsSaveResult, RequestID: m.RequestID, SessionID: m.SessionID, Error: protocol.Ptr(reason),
		})
	case *protocol.SessionAnnotationsClearMessage:
		d.sendToClient(client, protocol.SessionAnnotationsClearResultMessage{
			Event: protocol.EventSessionAnnotationsClearResult, RequestID: m.RequestID, SessionID: m.SessionID, Error: protocol.Ptr(reason),
		})
	case *protocol.SessionAnnotationsSubmitMessage:
		d.sendToClient(client, protocol.SessionAnnotationsSubmitResultMessage{
			Event: protocol.EventSessionAnnotationsSubmitResult, RequestID: m.RequestID, SessionID: protocol.TrimID(m.SessionID),
			Status: annotationSubmitStatusError, Error: protocol.Ptr(reason),
		})
	case *protocol.MarkdownAnnotationsGetMessage:
		d.sendToClient(client, protocol.MarkdownAnnotationsGetResultMessage{
			Event: protocol.EventMarkdownAnnotationsGetResult, RequestID: m.RequestID, DocumentUri: m.DocumentUri, SourceKind: m.SourceKind,
			Annotations: []protocol.MarkdownAnnotation{}, Error: protocol.Ptr(reason),
		})
	case *protocol.MarkdownAnnotationsSaveMessage:
		d.sendToClient(client, protocol.MarkdownAnnotationsSaveResultMessage{
			Event: protocol.EventMarkdownAnnotationsSaveResult, RequestID: m.RequestID, DocumentUri: m.DocumentUri, SourceKind: m.SourceKind, Error: protocol.Ptr(reason),
		})
	case *protocol.MarkdownAnnotationsSubmitMessage:
		d.sendToClient(client, protocol.MarkdownAnnotationsSubmitResultMessage{
			Event: protocol.EventMarkdownAnnotationsSubmitResult, RequestID: m.RequestID, DocumentUri: m.DocumentUri, SourceKind: m.SourceKind,
			Status: annotationSubmitStatusError, Error: protocol.Ptr(reason),
		})
	case *protocol.ChatWatchMessage:
		d.sendToClient(client, protocol.CourierEndedEvent{Event: protocol.EventCourierEnded, Courier: m.Courier, Reason: reason})
	case *protocol.ChatRowsMessage:
		d.sendToClient(client, &protocol.ChatRowsResultMessage{Event: protocol.EventChatRowsResult, RequestID: m.RequestID, Error: reason})
	case *protocol.ChatSendMessage:
		d.sendToClient(client, protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ChatStopMessage:
		d.sendToClient(client, protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ChatApproveMessage:
		d.sendToClient(client, protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ChatContinueMessage:
		d.sendToClient(client, protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ChatModelMessage:
		d.sendToClient(client, protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ChatPermissionModeMessage:
		d.sendToClient(client, protocol.ChatResultMessage{Event: protocol.EventChatResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ApprovalRuleRevokeMessage:
		d.sendToClient(client, chatResult(m.RequestID, nil, err))
	case *protocol.BotSetMessage:
		d.answerCommand(client, &m.RequestID, err)
	case *protocol.BotRevertMessage:
		d.answerCommand(client, &m.RequestID, err)
	case *protocol.BotRemoveMessage:
		d.answerCommand(client, &m.RequestID, err)
	case *protocol.RoutineNewMessage:
		d.answerCommand(client, &m.RequestID, err)
	case *protocol.RoutineSetMessage:
		d.answerCommand(client, &m.RequestID, err)
	case *protocol.RoutineRemoveMessage:
		d.answerCommand(client, &m.RequestID, err)
	case *protocol.RoutineRunMessage:
		d.answerCommand(client, &m.RequestID, err)
	case *protocol.RoutineRevertMessage:
		d.answerCommand(client, &m.RequestID, err)
	case *protocol.DelegateMessage:
		d.sendToClient(client, protocol.DelegateResultMessage{Event: protocol.EventDelegateResult, RequestID: protocol.Ptr(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.DelegateStatusMessage:
		d.sendToClient(client, protocol.DelegationOperationMessage{Event: protocol.EventDelegationOperation, Success: false, Error: protocol.Ptr(reason)})
	case *protocol.CrewStartMessage:
		d.sendToClient(client, protocol.CrewStartResultMessage{Event: protocol.EventCrewStartResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewCharterGetMessage:
		d.sendToClient(client, protocol.CrewCharterGetResultMessage{Event: protocol.EventCrewCharterGetResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewCharterSetMessage:
		d.sendToClient(client, protocol.CrewCharterSetResultMessage{Event: protocol.EventCrewCharterSetResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewHandoffsGetMessage:
		d.sendToClient(client, protocol.CrewHandoffsGetResultMessage{Event: protocol.EventCrewHandoffsGetResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewHandoffGetMessage:
		d.sendToClient(client, protocol.CrewHandoffGetResultMessage{Event: protocol.EventCrewHandoffGetResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewCloseMessage:
		d.sendToClient(client, protocol.CrewCloseResultMessage{Event: protocol.EventCrewCloseResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewApplyMessage:
		d.sendToClient(client, protocol.CrewApplyResultMessage{Event: protocol.EventCrewApplyResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewRenameMessage:
		d.sendToClient(client, protocol.CrewRenameResultMessage{Event: protocol.EventCrewRenameResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.CrewSetMessage:
		d.sendToClient(client, protocol.CrewSetResultMessage{Event: protocol.EventCrewSetResult, RequestID: protocol.Deref(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.AutomationDefinitionsGetMessage:
		d.sendToClient(client, protocol.AutomationDefinitionsResultMessage{Event: protocol.EventAutomationDefinitionsResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.AutomationApplyMessage:
		d.sendToClient(client, protocol.AutomationApplyResultMessage{Event: protocol.EventAutomationApplyResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.AutomationDefinitionGetMessage:
		d.sendToClient(client, protocol.AutomationDefinitionResultMessage{Event: protocol.EventAutomationDefinitionResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.AutomationRunsGetMessage:
		d.sendToClient(client, protocol.AutomationRunsResultMessage{Event: protocol.EventAutomationRunsResult, RequestID: m.RequestID, DefinitionID: m.DefinitionID, Error: protocol.Ptr(reason)})
	case *protocol.AutomationSetEnabledMessage:
		d.sendToClient(client, protocol.AutomationSetEnabledResultMessage{Event: protocol.EventAutomationSetEnabledResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.AutomationDeleteMessage:
		d.sendToClient(client, protocol.AutomationDeleteResultMessage{Event: protocol.EventAutomationDeleteResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.AutomationCleanupMessage:
		d.sendToClient(client, protocol.AutomationCleanupResultMessage{Event: protocol.EventAutomationCleanupResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.AutomationRunMessage:
		d.sendToClient(client, protocol.AutomationRunResultMessage{Event: protocol.EventAutomationRunResult, RequestID: protocol.Ptr(m.RequestID), Error: protocol.Ptr(reason)})
	case *protocol.TaskRetryMessage:
		d.sendToClient(client, protocol.TaskRetryResultMessage{Event: protocol.EventTaskRetryResult, RequestID: protocol.Deref(m.RequestID), Success: false, Error: protocol.Ptr(reason)})
	case *protocol.NotificationMarkReadMessage:
		d.sendToClient(client, protocol.NotificationMarkReadResultMessage{Event: protocol.EventNotificationMarkReadResult, RequestID: protocol.Deref(m.RequestID), Success: false, Error: protocol.Ptr(reason)})
	case *protocol.SetVentDismissedMessage:
		d.sendToClient(client, protocol.SetVentDismissedResultMessage{Event: protocol.EventSetVentDismissedResult, RequestID: m.RequestID, VentID: m.VentID, Error: protocol.Ptr(reason)})
	case *protocol.SetVentSendMessage:
		d.sendToClient(client, protocol.SetVentSendResultMessage{Event: protocol.EventSetVentSendResult, RequestID: m.RequestID, VentID: m.VentID, Error: protocol.Ptr(reason)})
	case *protocol.SetVentKindMessage:
		d.sendToClient(client, protocol.SetVentKindResultMessage{Event: protocol.EventSetVentKindResult, RequestID: m.RequestID, VentID: m.VentID, Error: protocol.Ptr(reason)})
	case *protocol.PlantVentSeedMessage:
		d.sendToClient(client, protocol.PlantVentSeedResultMessage{Event: protocol.EventPlantVentSeedResult, RequestID: m.RequestID, VentID: m.VentID, Error: protocol.Ptr(reason)})
	case *protocol.UnplantVentSeedMessage:
		d.sendToClient(client, protocol.UnplantVentSeedResultMessage{Event: protocol.EventUnplantVentSeedResult, RequestID: m.RequestID, VentID: m.VentID, Error: protocol.Ptr(reason)})
	case *protocol.RunModuleCommandMessage:
		d.sendToClient(client, protocol.RunModuleCommandResultEvent{Event: protocol.EventRunModuleCommandResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ChangeModuleDataMessage:
		d.sendToClient(client, protocol.ChangeModuleDataResultEvent{Event: protocol.EventChangeModuleDataResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ModulePictureReadMessage:
		d.sendToClient(client, &protocol.ModulePictureReadResultEvent{Event: protocol.EventModulePictureReadResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.SurfaceActionMessage:
		d.sendToClient(client, protocol.SurfaceActionResultEvent{Event: protocol.EventSurfaceActionResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.AskAnswerMessage:
		d.sendToClient(client, protocol.AskAnswerResultMessage{Event: protocol.EventAskAnswerResult, RequestID: m.RequestID, AskID: m.AskID, Error: protocol.Ptr(reason)})
	case *protocol.AskDismissMessage:
		d.sendToClient(client, protocol.AskDismissResultMessage{Event: protocol.EventAskDismissResult, RequestID: m.RequestID, AskID: m.AskID, Error: protocol.Ptr(reason)})
	case *protocol.AskFollowUpMessage:
		d.sendToClient(client, protocol.AskFollowUpResultMessage{Event: protocol.EventAskFollowUpResult, RequestID: m.RequestID, AskID: m.AskID, Error: protocol.Ptr(reason)})
	case *protocol.AskDraftSaveMessage:
		d.sendToClient(client, protocol.AskDraftSaveResultMessage{Event: protocol.EventAskDraftSaveResult, RequestID: m.RequestID, AskID: m.AskID, Error: protocol.Ptr(reason)})
	case *protocol.AskImageMessage:
		d.sendToClient(client, protocol.AskImageResultMessage{Event: protocol.EventAskImageResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.AskSeedMentionsMessage:
		d.sendToClient(client, protocol.AskSeedMentionsResultMessage{Event: protocol.EventAskSeedMentionsResult, RequestID: m.RequestID, Mentions: []protocol.AskSeedMention{}, Error: protocol.Ptr(reason)})
	case *protocol.ArtifactCommentMessage:
		d.sendToClient(client, protocol.ArtifactCommentResultMessage{Event: protocol.EventArtifactCommentResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.QuickCaptureSendMessage, *protocol.QuickCaptureGetMessage, *protocol.QuickCaptureListMessage:
		d.sendToClient(client, protocol.QuickCaptureResultMessage{Event: protocol.EventQuickCaptureResult, ProfileID: client.selectedProfile(), RequestID: scopeOf(msg).requestID, Error: protocol.Ptr(reason)})
	case *protocol.AttachmentPutMessage, *protocol.AttachmentGetMessage, *protocol.AttachmentDiscardMessage:
		d.sendToClient(client, protocol.AttachmentResultMessage{Event: protocol.EventAttachmentResult, ProfileID: client.selectedProfile(), RequestID: scopeOf(msg).requestID, Error: protocol.Ptr(reason)})
	case *protocol.ViewRunMessage:
		d.sendToClient(client, protocol.ViewRunResultMessage{Event: protocol.EventViewRunResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ViewAnswerMessage:
		d.sendToClient(client, protocol.ViewAnswerResultMessage{Event: protocol.EventViewAnswerResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.ViewSendMessage:
		d.sendToClient(client, protocol.ViewSendResultMessage{Event: protocol.EventViewSendResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.OpenMarkdownMessage:
		d.sendToClient(client, protocol.OpenMarkdownResultMessage{Event: protocol.EventOpenMarkdownResult, RequestID: m.RequestID, Path: m.Path, Error: protocol.Ptr(reason)})
	case *protocol.OpenSeedMessage:
		d.sendToClient(client, protocol.OpenSeedResultMessage{Event: protocol.EventOpenSeedResult, RequestID: m.RequestID, SeedID: strings.TrimSpace(m.SeedID), Error: protocol.Ptr(reason)})
	case *protocol.GardenBedSaveMessage:
		d.sendToClient(client, protocol.GardenBedSaveResultMessage{Event: protocol.EventGardenBedSaveResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.GardenBedDeleteMessage:
		d.sendToClient(client, protocol.GardenBedDeleteResultMessage{Event: protocol.EventGardenBedDeleteResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.SeedBedSetMessage:
		d.sendToClient(client, protocol.SeedBedSetResultMessage{Event: protocol.EventSeedBedSetResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.CreateWorktreeMessage:
		d.sendToClient(client, protocol.CreateWorktreeResultMessage{Event: protocol.EventCreateWorktreeResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.CreateWorktreeFromBranchMessage:
		d.sendToClient(client, protocol.CreateWorktreeResultMessage{Event: protocol.EventCreateWorktreeResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.DeleteWorktreeMessage:
		d.sendToClient(client, protocol.DeleteWorktreeResultMessage{Event: protocol.EventDeleteWorktreeResult, RequestID: m.RequestID, Path: m.Path, ReasonKind: string(deleteWorktreeFailureKept), Error: protocol.Ptr(reason)})
	case *protocol.WorktreeListMessage:
		d.sendToClient(client, &protocol.WebSocketEvent{Event: protocol.EventWorktreeListResult, RequestID: m.RequestID, Success: protocol.Ptr(false), Error: protocol.Ptr(reason)})
	case *protocol.WorktreeKeepMessage:
		d.sendToClient(client, &protocol.WebSocketEvent{Event: protocol.EventWorktreeKeepResult, RequestID: m.RequestID, Success: protocol.Ptr(false), Error: protocol.Ptr(reason)})
	case *protocol.WorktreeRestoreMessage:
		d.sendToClient(client, protocol.WorktreeRestoreResultEvent{Event: protocol.EventWorktreeRestoreResult, RequestID: m.RequestID, WorktreeRestoreResult: protocol.WorktreeRestoreResult{Path: m.Path, ReasonKind: string(restoreUnauthorized), Error: protocol.Ptr(reason)}})
	case *protocol.WorktreeDiscardMessage:
		d.sendToClient(client, protocol.WorktreeDiscardResultEvent{Event: protocol.EventWorktreeDiscardResult, RequestID: m.RequestID, WorktreeDiscardResult: protocol.WorktreeDiscardResult{Path: m.Path, ReasonKind: string(discardUnauthorized), Error: protocol.Ptr(reason)}})
	case *protocol.KeptConversationKeepMessage:
		d.sendToClient(client, &protocol.WebSocketEvent{Event: protocol.EventKeptConversationKeepResult, RequestID: m.RequestID, Success: protocol.Ptr(false), Error: protocol.Ptr(reason)})
	case *protocol.KeptConversationForgetMessage:
		d.sendToClient(client, &protocol.WebSocketEvent{Event: protocol.EventKeptConversationForgetResult, RequestID: m.RequestID, Success: protocol.Ptr(false), Error: protocol.Ptr(reason)})
	case *protocol.DocCollabSetMessage:
		d.sendToClient(client, protocol.DocCollabResultMessage{Event: protocol.EventDocCollabResult, RequestID: m.RequestID, Ok: false, Path: m.Path, Host: wireHost(protocol.Deref(m.Host)), Error: protocol.Ptr(reason)})
	case *protocol.DocBlockOpenMessage:
		d.sendToClient(client, protocol.DocBlockSnapshotMessage{Event: protocol.EventDocBlockSnapshot, RequestID: m.RequestID, Success: false, Error: protocol.Ptr(reason)})
	case *protocol.CodeNavSetupMessage:
		d.sendToClient(client, protocol.CodeNavSetupResultMessage{Event: protocol.EventCodeNavSetupResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.StartUpdateMessage:
		d.sendToClient(client, protocol.StartUpdateResultMessage{Event: protocol.EventStartUpdateResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.DeclineUpdateMessage:
		d.sendToClient(client, protocol.DeclineUpdateResultMessage{Event: protocol.EventDeclineUpdateResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	case *protocol.RestartSharedCodexMessage:
		d.sendToClient(client, protocol.RestartSharedCodexResultMessage{Event: protocol.EventRestartSharedCodexResult, RequestID: m.RequestID, ProfileID: m.ProfileID, Error: protocol.Ptr(reason)})
	case *protocol.InstallCodexUpdateMessage:
		d.sendToClient(client, protocol.InstallCodexUpdateResultMessage{Event: protocol.EventInstallCodexUpdateResult, RequestID: m.RequestID, ProfileID: client.selectedProfile(), Error: protocol.Ptr(reason)})
	case *protocol.GetCommandUsageMessage:
		d.sendToClient(client, protocol.GetCommandUsageResultMessage{Event: protocol.EventGetCommandUsageResult, RequestID: m.RequestID, ProfileID: m.ProfileID, Entries: []protocol.CommandUsage{}, Error: protocol.Ptr(reason)})
	case *protocol.RecordCommandUsageMessage:
		d.sendToClient(client, protocol.RecordCommandUsageResultMessage{Event: protocol.EventRecordCommandUsageResult, RequestID: m.RequestID, Error: protocol.Ptr(reason)})
	default:
		d.sendCommandError(client, cmd, reason)
	}
}

func (d *Daemon) sendProfileActionRefusal(client *wsClient, action, requestID string, code protocol.ProfileErrorCode, reason string) {
	d.sendToClient(client, protocol.ProfileActionResultMessage{
		Event:     protocol.EventProfileActionResult,
		RequestID: requestID,
		Action:    action,
		Error:     protocol.Ptr(reason),
		ErrorCode: &code,
	})
}
