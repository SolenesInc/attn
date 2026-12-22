package main

import (
	"bytes"
	"context"
	"fmt"
	"os"
	"slices"
	"strings"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/builtin"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
)

const (
	beginMarker = "<!-- BEGIN GENERATED HARNESS TABLE -->"
	endMarker   = "<!-- END GENERATED HARNESS TABLE -->"
)

type stubHost struct {
	harness.Host
	allOn bool
	asked []string
}

func (*stubHost) Logf(string, ...any) {}

func (h *stubHost) Setting(s *setting.Setting) string {
	if s == nil {
		return ""
	}
	if !slices.Contains(h.asked, s.Key) {
		h.asked = append(h.asked, s.Key)
	}
	if h.allOn {
		return "true"
	}
	return s.Default
}

func (*stubHost) Terminals() harness.HostTerminals { return nil }

func (*stubHost) ExecutableHealth(_ harness.ID, _ harness.Kind, _ harness.Executable, offered bool) harness.Health {
	return harness.Health{Offered: offered}
}

func (*stubHost) RegisterClientCommand(string, bool, func(string, any) any)                  {}
func (*stubHost) RegisterSocketCommand(string, func(context.Context, any) protocol.Response) {}
func (*stubHost) RegisterCatalogCommand(string, command.Handler)                             {}
func (*stubHost) RegisterProfileSnapshot(harness.ProfileSnapshot) func(...string) {
	return func(...string) {}
}

type capabilityRow struct {
	label  string
	cell   func(column) string
	plugin string
}

type column struct {
	harness harness.Harness
	kind    harness.Kind
	adapter harness.Adapter
}

func main() {
	if len(os.Args) != 2 {
		fmt.Fprintf(os.Stderr, "usage: harnessdoc <path-to-harnesses.md>\n")
		os.Exit(2)
	}
	if err := generate(os.Args[1]); err != nil {
		fmt.Fprintf(os.Stderr, "harnessdoc: %v\n", err)
		os.Exit(1)
	}
}

func clearAgentEnv() {
	for _, entry := range os.Environ() {
		key, _, _ := strings.Cut(entry, "=")
		if strings.HasPrefix(key, "ATTN_AGENT_") {
			_ = os.Unsetenv(key)
		}
	}
}

func generate(path string) error {
	clearAgentEnv()
	raw, err := os.ReadFile(path)
	if err != nil {
		return err
	}
	content := string(raw)
	start := strings.Index(content, beginMarker)
	end := strings.Index(content, endMarker)
	if start < 0 || end < 0 || end <= start {
		return fmt.Errorf("%s must contain %s and %s markers", path, beginMarker, endMarker)
	}

	host := &stubHost{}
	harnesses := builtin.All(func(string) harness.Host { return host }, builtin.Chats{})
	slices.SortFunc(harnesses, func(a, b harness.Harness) int {
		return strings.Compare(a.ID, b.ID)
	})
	var columns []column
	for _, h := range harnesses {
		for kind, a := range h.Adapters() {
			columns = append(columns, column{h, kind, a})
		}
	}

	table := renderTable(host, columns)
	updated := content[:start+len(beginMarker)] + "\n" + table + content[end:]
	if bytes.Equal(raw, []byte(updated)) {
		return nil
	}
	return os.WriteFile(path, []byte(updated), 0o644)
}

func renderTable(host *stubHost, columns []column) string {
	ctx := context.Background()
	rows := []capabilityRow{
		{
			label: "Offered by default",
			cell: func(c column) string {
				host.allOn, host.asked = false, nil
				if c.adapter.Health(ctx).Offered {
					return "Yes"
				}
				host.allOn, host.asked = true, nil
				offered := c.adapter.Health(ctx).Offered
				host.allOn = false
				if offered && len(host.asked) > 0 {
					return fmt.Sprintf("Experimental (`%s`)", strings.Join(host.asked, "`, `"))
				}
				return "No"
			},
			plugin: "While plugin is connected",
		},
		{
			label: "Executable setting",
			cell: func(c column) string {
				exe := c.adapter.Facts().Executable
				if exe.Default == "" {
					return "No"
				}
				return fmt.Sprintf("`%s_%s_executable` (`%s`, default `%s`)", c.harness.ID, c.kind, exe.Env, exe.Default)
			},
			plugin: "Owned by plugin (optional `<harness>_terminal_executable`)",
		},
		{
			label:  "Resume closed session",
			cell:   func(c column) string { return yesNo(c.adapter.Facts().Options.Resume) },
			plugin: "Declared (`resume`)",
		},
		{
			label:  "YOLO approval bypass",
			cell:   func(c column) string { return yesNo(c.adapter.Facts().Options.Yolo) },
			plugin: "Declared (`yolo`)",
		},
		{
			label: "Auto-approve",
			cell: func(c column) string {
				opts := c.adapter.Facts().Options
				if !opts.AutoApprove && opts.AutoApproveUnreviewed {
					return "Automations only (unreviewed)"
				}
				if !opts.AutoApprove {
					return "No"
				}
				if opts.AutoApproveUnreviewed {
					return "Yes (unreviewed)"
				}
				return "Yes"
			},
			plugin: "No",
		},
		{
			label:  "Automation executable override",
			cell:   func(c column) string { return yesNo(c.adapter.Facts().Options.AutomationExecutable) },
			plugin: "No",
		},
		{
			label:  "Initial prompt and delegation",
			cell:   func(c column) string { return yesNo(c.adapter.Facts().Options.InitialPrompt) },
			plugin: "Declared (`initial_prompt`)",
		},
		{
			label:  "Launch guidance",
			cell:   func(c column) string { return yesNo(c.adapter.Facts().Options.LaunchInstructions) },
			plugin: "Declared (`launch_instructions`)",
		},
		{
			label:  "Model pin",
			cell:   func(c column) string { return yesNo(c.adapter.Facts().Options.ModelPin) },
			plugin: "Declared (`model_pin`)",
		},
		{
			label:  "Effort pin",
			cell:   func(c column) string { return yesNo(c.adapter.Facts().Options.EffortPin) },
			plugin: "Declared (`effort_pin`)",
		},
		{
			label:  "Efforts per model",
			cell:   func(c column) string { return yesNo(c.adapter.Facts().Options.ModelEfforts) },
			plugin: "Declared (`model_efforts`)",
		},
		{
			label:  "Model discovery",
			cell:   func(c column) string { return yesNo(c.adapter.Facts().ModelDiscovery) },
			plugin: "Declared (`model_discovery`)",
		},
		{
			label:  "Context window cap",
			cell:   func(c column) string { return yesNo(c.adapter.Facts().Options.ContextCap) },
			plugin: "No",
		},
		{
			label:  "Automation advisor model",
			cell:   func(c column) string { return yesNo(c.adapter.Facts().Options.Advisor) },
			plugin: "No",
		},
		{
			label: "One-shot calls (background tasks and `attn model`)",
			cell: func(c column) string {
				_, ok := harness.As[harness.OneShot](c.adapter)
				return yesNo(ok)
			},
			plugin: "No",
		},
		{
			label:  "Session activity lines",
			cell:   func(c column) string { return yesNo(c.adapter.Facts().Activity) },
			plugin: "No",
		},
		{
			label: "Lost-terminal state recovery",
			cell: func(c column) string {
				if c.adapter.Facts().Recovery == harness.ByServer {
					return "From server"
				}
				return "From terminal claims"
			},
			plugin: "From terminal claims",
		},
		{
			label: "Folder trust pre-check",
			cell: func(c column) string {
				_, ok := harness.As[harness.Trust](c.adapter)
				return yesNo(ok)
			},
			plugin: "No",
		},
	}

	var b strings.Builder
	b.WriteString("| Capability |")
	for _, c := range columns {
		fmt.Fprintf(&b, " %s (%s) |", c.harness.DisplayName, c.kind)
	}
	b.WriteString(" Plugin harness |\n")

	b.WriteString("|---|")
	for range columns {
		b.WriteString("---|")
	}
	b.WriteString("---|\n")

	for _, row := range rows {
		fmt.Fprintf(&b, "| %s |", row.label)
		for _, c := range columns {
			fmt.Fprintf(&b, " %s |", row.cell(c))
		}
		fmt.Fprintf(&b, " %s |\n", row.plugin)
	}
	return b.String()
}

func yesNo(v bool) string {
	if v {
		return "Yes"
	}
	return "No"
}
