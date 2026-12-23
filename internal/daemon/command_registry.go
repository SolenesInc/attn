package daemon

import (
	"bufio"
	"context"
	"net"

	"github.com/victorarias/attn/internal/protocol"
)

type recoveryRule int

const (
	servedInRecovery recoveryRule = iota + 1
	refusedInRecovery
)

type turn int

const (
	runsOnClient turn = iota + 1
	runsBesideClient
	runsInOrder
	runsBesideClientInOrder
)

type way struct {
	turn  turn
	order protocol.TerminalID
}

func holdsClient[M any](*wsClient, M) way { return way{turn: runsOnClient} }

func holdsClientThenQueues[M any](*wsClient, M) way { return way{turn: runsOnClient} }

func sendsAheadOfAnswers[M any](*wsClient, M) way { return way{turn: runsOnClient} }

func besideClient[M any](*wsClient, M) way { return way{turn: runsBesideClient} }

func inOrder(terminal protocol.TerminalID) way { return way{turn: runsInOrder, order: terminal} }

func besideClientInOrder(terminal protocol.TerminalID) way {
	return way{turn: runsBesideClientInOrder, order: terminal}
}

func (d *Daemon) besideClientInOrderWhenRemote(session protocol.SessionID) way {
	session = protocol.TrimID(session)
	if d.sessionHost(session) == "" {
		return way{turn: runsOnClient}
	}
	return besideClientInOrder(d.sessionOrder(session))
}

type appCall struct {
	client       *wsClient
	profile      string
	profileEnded context.Context
	trusted      bool
	stages       *commandStages
}

type appCommand struct {
	recovery recoveryRule
	unlogged bool
	run      func(client *wsClient, msg any, stages *commandStages)
}

func (c *appCommand) quiet() { c.unlogged = true }

type socketCall struct {
	ctx     context.Context
	conn    net.Conn
	reader  *bufio.Reader
	caller  protocol.SessionID
	profile string
	by      socketCaller
}

type socketCommand struct {
	recovery recoveryRule
	run      func(call socketCall, msg any)
	answer   func(ctx context.Context, msg any) protocol.Response
}

type commandRegistry struct {
	daemon *Daemon
	app    map[string]*appCommand
	socket map[string]*socketCommand
}

func onApp[M any](commands *commandRegistry, cmd string, pick func(*wsClient, M) way, recovery recoveryRule, handle func(*wsClient, M)) *appCommand {
	return onAppCall(commands, cmd, pick, recovery, func(call appCall, msg M) { handle(call.client, msg) })
}

func onAppCall[M any](commands *commandRegistry, cmd string, pick func(*wsClient, M) way, recovery recoveryRule, handle func(appCall, M)) *appCommand {
	command := &appCommand{recovery: recovery, run: func(client *wsClient, raw any, stages *commandStages) {
		msg := raw.(M)
		profileEnded, profile := client.profileContext()
		call := appCall{client: client, profile: profile, profileEnded: profileEnded, trusted: client.isTrustedAppClient(), stages: stages}
		commands.daemon.runAppCommand(client, cmd, pick(client, msg), func() { handle(call, msg) })
	}}
	commands.app[cmd] = command
	return command
}

func onSocket[M any](commands *commandRegistry, cmd string, recovery recoveryRule, handle func(net.Conn, M)) *socketCommand {
	return onSocketCall(commands, cmd, recovery, func(call socketCall, msg M) { handle(call.conn, msg) })
}

func onSocketCall[M any](commands *commandRegistry, cmd string, recovery recoveryRule, handle func(socketCall, M)) *socketCommand {
	command := &socketCommand{recovery: recovery, run: func(call socketCall, raw any) { handle(call, raw.(M)) }}
	commands.socket[cmd] = command
	return command
}

func (d *Daemon) runAppCommand(client *wsClient, cmd string, way way, run func()) {
	switch way.turn {
	case runsOnClient:
		run()
	case runsBesideClient:
		d.life.Go(cmd, run)
	case runsInOrder:
		d.inTerminalOrder(client, way.order, run)
	case runsBesideClientInOrder:
		d.offPumpInTerminalOrder(client, way.order, run)
	}
}

func (d *Daemon) registerCommands() {
	commands := &commandRegistry{daemon: d, app: make(map[string]*appCommand), socket: make(map[string]*socketCommand)}
	d.registry = commands
	d.registerProfileAndDesktopCommands(commands)
	d.registerDesktopTileCommands(commands)
	d.registerHomeDesktopCommands(commands)
	d.registerLaunchDesktopCommands(commands)
	d.registerForkOfferCommands(commands)
	d.registerMachineCommands(commands)
	d.registerRepositoryCommands(commands)
	d.registerTaskCommands(commands)
	d.registerSessionLedgerCommands(commands)
	d.registerNotificationCommands(commands)
	d.registerAnalyticsCommands(commands)
	d.registerVentCommands(commands)
	d.registerSenderCommands(commands)
	d.registerPhoneCommands(commands)
	d.registerQuickCaptureCommands(commands)
	d.registerBroutCommands(commands)
	d.registerCrewCommands(commands)
	d.registerFileCommands(commands)
	d.registerDelegationCommands(commands)
	d.registerSeedCommands(commands)
	d.registerAutomationCommands(commands)
	d.registerBotCommands(commands)
	d.registerAskCommands(commands)
	d.registerDraftCommands(commands)
	d.registerPluginCommands(commands)
	d.registerHomeCommands(commands)
	d.registerModuleCommands(commands)
	d.registerWorktreeCommands(commands)
	d.registerChatCommands(commands)
	d.registerAnnotationCommands(commands)
	d.registerPullRequestCommands(commands)
	d.registerSessionCommands(commands)
	d.registerLiveDocCommands(commands)
	d.registerAppAnswerCommands(commands)
	d.registerTileCommands(commands)
	d.registerSettingCommands(commands)
	d.registerTerminalCommands(commands)
	d.registerUpdateCommands(commands)
	d.registerOutpostCommands(commands)
	d.registerClientCommands(commands)
	d.registerReviewCommands(commands)
	d.registerDocumentCommands(commands)
	d.registerHookCommands(commands)
	d.registerCatalogCommands(commands)
}
