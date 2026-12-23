package daemon

type recoveryRule int

const (
	servedInRecovery recoveryRule = iota + 1
	refusedInRecovery
)

type way int

const (
	runsOnClient way = iota + 1
	runsBesideClient
)

func holdsClient[M any](*wsClient, M) way { return runsOnClient }

func holdsClientThenQueues[M any](*wsClient, M) way { return runsOnClient }

func besideClient[M any](*wsClient, M) way { return runsBesideClient }

type appCall struct {
	client  *wsClient
	profile string
}

type appCommand struct {
	recovery recoveryRule
	unlogged bool
	run      func(client *wsClient, msg any)
}

func (c *appCommand) quiet() { c.unlogged = true }

type commandRegistry struct {
	daemon *Daemon
	app    map[string]*appCommand
}

func onApp[M any](commands *commandRegistry, cmd string, pick func(*wsClient, M) way, recovery recoveryRule, handle func(*wsClient, M)) *appCommand {
	return onAppCall(commands, cmd, pick, recovery, func(call appCall, msg M) { handle(call.client, msg) })
}

func onAppCall[M any](commands *commandRegistry, cmd string, pick func(*wsClient, M) way, recovery recoveryRule, handle func(appCall, M)) *appCommand {
	command := &appCommand{recovery: recovery, run: func(client *wsClient, raw any) {
		msg := raw.(M)
		call := appCall{client: client, profile: client.selectedProfile()}
		commands.daemon.runAppCommand(cmd, pick(client, msg), func() { handle(call, msg) })
	}}
	commands.app[cmd] = command
	return command
}

func (d *Daemon) runAppCommand(cmd string, way way, run func()) {
	switch way {
	case runsOnClient:
		run()
	case runsBesideClient:
		d.life.Go(cmd, run)
	}
}

func (d *Daemon) registerCommands() {
	commands := &commandRegistry{daemon: d, app: make(map[string]*appCommand)}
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
}
