package daemon

type recoveryRule int

const (
	servedInRecovery recoveryRule = iota + 1
	refusedInRecovery
)

type way int

const (
	runsOnClient way = iota + 1
)

func holdsClient[M any](*wsClient, M) way { return runsOnClient }

func holdsClientThenQueues[M any](*wsClient, M) way { return runsOnClient }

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
	command := &appCommand{recovery: recovery, run: func(client *wsClient, raw any) {
		msg := raw.(M)
		commands.daemon.runAppCommand(pick(client, msg), func() { handle(client, msg) })
	}}
	commands.app[cmd] = command
	return command
}

func (d *Daemon) runAppCommand(way way, run func()) {
	switch way {
	case runsOnClient:
		run()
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
}
