package main

import (
	"context"
	"encoding/json"
	"flag"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/plugins"
	"github.com/victorarias/attn/internal/protocol"
	"nhooyr.io/websocket"
)

type pluginCommandResult struct {
	OK              bool              `json:"ok"`
	Plugin          *plugins.Manifest `json:"plugin,omitempty"`
	PluginDir       string            `json:"plugin_dir,omitempty"`
	LinkTarget      string            `json:"link_target,omitempty"`
	RestartRequired bool              `json:"restart_required,omitempty"`
	Name            string            `json:"name,omitempty"`
}

type pluginListResult struct {
	Plugins []protocol.PluginInfo  `json:"plugins"`
	Issues  []protocol.PluginIssue `json:"issues,omitempty"`
}

const pluginUsage = `usage: attn plugin <command> [arguments]

Commands:
  install <source>          install a copy from a directory, a .tgz archive or a Git URL, replacing an installed copy
  link <dir>                link a local checkout, replacing an installed copy
  reload <name> [--no-install]
                            restart a plugin from its current files, running bun install first unless --no-install
  update <name>             install a copied plugin again from the source it was installed from
  enable <name>             enable a disabled plugin
  disable <name>            disable an installed plugin without removing its files
  list                      list installed plugins
  uninstall <name>          remove a plugin that drives no open session
  remove <name>             same as uninstall

install and link also take the source as --path <dir>. Replacing, reloading and
updating a plugin restart it without closing the sessions it drives; when a
replacement fails to start, attn restores the previous copy.
`

const pluginActionTimeout = 5 * time.Minute

func runPluginCommand() {
	if len(os.Args) < 3 {
		fmt.Fprint(os.Stderr, pluginUsage)
		exit(1)
	}

	switch os.Args[2] {
	case "help", "--help", "-h":
		fmt.Print(pluginUsage)
	case "install":
		setCommandPath("plugin install")
		runPluginInstallFromSource("install", false)
	case "link":
		setCommandPath("plugin link")
		runPluginInstallFromSource("link", true)
	case "reload":
		setCommandPath("plugin reload")
		runPluginReload()
	case "update":
		setCommandPath("plugin update")
		runPluginUpdate()
	case "enable":
		setCommandPath("plugin enable")
		runPluginSetEnabled(true)
	case "disable":
		setCommandPath("plugin disable")
		runPluginSetEnabled(false)
	case "list":
		setCommandPath("plugin list")
		runPluginList()
	case "uninstall":
		setCommandPath("plugin uninstall")
		runPluginUninstall()
	case "remove":
		setCommandPath("plugin remove")
		runPluginRemove()
	default:
		recordUsageError("plugin", usageErrorUnknownCommand)
		fmt.Fprintf(os.Stderr, "unknown plugin command: %s\n%s", os.Args[2], pluginUsage)
		exit(1)
	}
}

func parsePluginArgs(fs *flag.FlagSet, args []string) []string {
	var positional []string
	for {
		_ = parseFlags(fs, args)
		rest := fs.Args()
		if len(rest) == 0 {
			return positional
		}
		positional = append(positional, rest[0])
		args = rest[1:]
	}
}

func runPluginInstallFromSource(verb string, link bool) {
	fs := flag.NewFlagSet("plugin "+verb, flag.ExitOnError)
	path := fs.String("path", "", "local plugin directory")
	positional := parsePluginArgs(fs, os.Args[3:])
	usage := fmt.Sprintf("usage: attn plugin %s <source>", verb)
	if link {
		usage = "usage: attn plugin link <dir>"
	}
	source := strings.TrimSpace(*path)
	switch {
	case len(positional) > 1 || (len(positional) == 1 && source != ""):
		fmt.Fprintln(os.Stderr, usage)
		exit(1)
	case len(positional) == 1:
		source = strings.TrimSpace(positional[0])
	}
	if source == "" {
		fmt.Fprintln(os.Stderr, usage)
		exit(1)
	}
	if link || !plugins.IsGitSource(source) {
		resolved, err := resolveCLIPath(source)
		if err != nil {
			fmt.Fprintf(os.Stderr, "plugin %s: %v\n", verb, err)
			exit(1)
		}
		source = resolved
	}
	payload := map[string]any{"cmd": protocol.CmdInstallPlugin, "source": source}
	if link {
		payload["link"] = true
	}
	printPluginAction(verb, payload)
}

func runPluginReload() {
	fs := flag.NewFlagSet("plugin reload", flag.ExitOnError)
	noInstall := fs.Bool("no-install", false, "restart without running bun install")
	positional := parsePluginArgs(fs, os.Args[3:])
	if len(positional) != 1 || strings.TrimSpace(positional[0]) == "" {
		fmt.Fprintln(os.Stderr, "usage: attn plugin reload <name> [--no-install]")
		exit(1)
	}
	payload := map[string]any{"cmd": protocol.CmdReloadPlugin, "name": strings.TrimSpace(positional[0])}
	if *noInstall {
		payload["skip_install"] = true
	}
	printPluginAction("reload", payload)
}

func runPluginUpdate() {
	if len(os.Args) != 4 || strings.TrimSpace(os.Args[3]) == "" {
		fmt.Fprintln(os.Stderr, "usage: attn plugin update <name>")
		exit(1)
	}
	printPluginAction("update", map[string]any{"cmd": protocol.CmdUpdatePlugin, "name": strings.TrimSpace(os.Args[3])})
}

func runPluginSetEnabled(enabled bool) {
	verb := "disable"
	if enabled {
		verb = "enable"
	}
	if len(os.Args) != 4 || strings.TrimSpace(os.Args[3]) == "" {
		fmt.Fprintf(os.Stderr, "usage: attn plugin %s <name>\n", verb)
		exit(1)
	}
	name := strings.TrimSpace(os.Args[3])
	if _, err := pluginDaemonRequest(
		map[string]any{"cmd": protocol.CmdSetPluginEnabled, "name": name, "enabled": enabled},
		protocol.EventPluginActionResult,
		verb,
		30*time.Second,
	); err != nil {
		fmt.Fprintf(os.Stderr, "plugin %s: %v\n", verb, err)
		exit(1)
	}
	printJSON(pluginCommandResult{OK: true, Name: name})
}

func printPluginAction(action string, payload map[string]any) {
	result, err := installedPluginViaDaemon(payload, action)
	if err != nil {
		fmt.Fprintf(os.Stderr, "plugin %s: %v\n", action, err)
		exit(1)
	}
	printJSON(result)
}

func runPluginList() {
	event, err := pluginDaemonRequest(map[string]any{"cmd": protocol.CmdListPlugins}, protocol.EventPluginsUpdated, "", 10*time.Second)
	if err != nil {
		fmt.Fprintf(os.Stderr, "plugin list: %v\n", err)
		exit(1)
	}
	var result pluginListResult
	payload, _ := json.Marshal(event)
	if err := json.Unmarshal(payload, &result); err != nil {
		fmt.Fprintf(os.Stderr, "plugin list: decode response: %v\n", err)
		exit(1)
	}
	printJSON(result)
}

func runPluginUninstall() {
	if len(os.Args) != 4 || strings.TrimSpace(os.Args[3]) == "" {
		fmt.Fprintln(os.Stderr, "usage: attn plugin uninstall <name>")
		exit(1)
	}
	name := strings.TrimSpace(os.Args[3])
	if _, err := pluginDaemonRequest(map[string]any{"cmd": protocol.CmdUninstallPlugin, "name": name}, protocol.EventPluginActionResult, "uninstall", 30*time.Second); err != nil {
		fmt.Fprintf(os.Stderr, "plugin uninstall: %v\n", err)
		exit(1)
	}
	printJSON(pluginCommandResult{OK: true, Name: name})
}

func runPluginRemove() {
	if len(os.Args) != 4 || strings.TrimSpace(os.Args[3]) == "" {
		fmt.Fprintln(os.Stderr, "usage: attn plugin remove <name>")
		exit(1)
	}
	name := strings.TrimSpace(os.Args[3])
	result, err := removePluginViaDaemon(name)
	if err != nil {
		fmt.Fprintf(os.Stderr, "plugin remove: %v\n", err)
		exit(1)
	}
	printJSON(result)
}

func installedPluginViaDaemon(payload map[string]any, action string) (pluginCommandResult, error) {
	event, err := pluginDaemonRequest(payload, protocol.EventPluginActionResult, action, pluginActionTimeout)
	if err != nil {
		return pluginCommandResult{}, err
	}
	name, _ := event["name"].(string)
	name = strings.TrimSpace(name)
	if name == "" {
		return pluginCommandResult{}, fmt.Errorf("daemon returned no installed plugin name")
	}
	manifest, err := plugins.LoadManifest(filepath.Join(config.PluginDir(), name, plugins.ManifestName))
	if err != nil {
		return pluginCommandResult{}, fmt.Errorf("load installed plugin %q: %w", name, err)
	}
	result := pluginCommandResult{
		OK:        true,
		Plugin:    &manifest,
		PluginDir: config.PluginDir(),
		Name:      name,
	}
	if target, err := os.Readlink(filepath.Join(config.PluginDir(), name)); err == nil {
		result.LinkTarget = target
	}
	return result, nil
}

func removePluginViaDaemon(name string) (pluginCommandResult, error) {
	if _, err := pluginDaemonRequest(
		map[string]any{"cmd": protocol.CmdRemovePlugin, "name": name},
		protocol.EventPluginActionResult,
		"remove",
		30*time.Second,
	); err != nil {
		return pluginCommandResult{}, err
	}
	return pluginCommandResult{OK: true, PluginDir: config.PluginDir(), Name: name}, nil
}

func resolveCLIPath(path string) (string, error) {
	switch {
	case path == "~":
		home, err := os.UserHomeDir()
		if err != nil {
			return "", fmt.Errorf("resolve home directory: %w", err)
		}
		path = home
	case strings.HasPrefix(path, "~/"):
		home, err := os.UserHomeDir()
		if err != nil {
			return "", fmt.Errorf("resolve home directory: %w", err)
		}
		path = filepath.Join(home, path[2:])
	}
	resolved, err := filepath.Abs(path)
	if err != nil {
		return "", fmt.Errorf("resolve path %q: %w", path, err)
	}
	return resolved, nil
}

func pluginDaemonRequest(payload map[string]any, expectedEvent, expectedAction string, timeout time.Duration) (map[string]any, error) {
	ctx, cancel := context.WithTimeout(context.Background(), timeout)
	defer cancel()
	url := "ws://" + net.JoinHostPort("127.0.0.1", config.WSPort()) + "/ws"
	conn, _, err := websocket.Dial(ctx, url, nil)
	if err != nil {
		return nil, fmt.Errorf("connect to daemon: %w", err)
	}
	conn.SetReadLimit(16 << 20)
	defer conn.Close(websocket.StatusNormalClosure, "")
	hello := map[string]any{
		"cmd":          protocol.CmdClientHello,
		"client_kind":  "attn-cli",
		"version":      "protocol-" + protocol.ProtocolVersion,
		"capabilities": []string{},
		"client_token": config.ClientToken(),
	}
	if err := writePluginDaemonMessage(ctx, conn, hello); err != nil {
		return nil, err
	}
	if _, _, err := conn.Read(ctx); err != nil {
		return nil, fmt.Errorf("read daemon state: %w", err)
	}
	if err := writePluginDaemonMessage(ctx, conn, payload); err != nil {
		return nil, err
	}
	for {
		_, data, err := conn.Read(ctx)
		if err != nil {
			return nil, fmt.Errorf("wait for daemon response: %w", err)
		}
		var event map[string]any
		if json.Unmarshal(data, &event) != nil || event["event"] != expectedEvent {
			continue
		}
		if expectedAction != "" && event["action"] != expectedAction {
			continue
		}
		if success, present := event["success"].(bool); present && !success {
			message, _ := event["error"].(string)
			if message == "" {
				message = "plugin action failed"
			}
			return nil, fmt.Errorf("%s", message)
		}
		return event, nil
	}
}

func writePluginDaemonMessage(ctx context.Context, conn *websocket.Conn, payload map[string]any) error {
	body, err := json.Marshal(payload)
	if err != nil {
		return err
	}
	if err := conn.Write(ctx, websocket.MessageText, body); err != nil {
		return fmt.Errorf("write daemon command: %w", err)
	}
	return nil
}
