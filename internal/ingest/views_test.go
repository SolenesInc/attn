package ingest

import (
	"regexp"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/analytics"
)

var jsonExtractRe = regexp.MustCompile(`JSONExtract(?:String|Int|UInt)?\([^,]+,\s*((?:'[^']+'\s*,\s*)*'[^']+')`)

func extractedFields(query string) map[string]bool {
	fields := map[string]bool{}
	for _, match := range jsonExtractRe.FindAllStringSubmatch(query, -1) {
		rawArgs := strings.Split(match[1], ",")
		var parts []string
		for _, arg := range rawArgs {
			part := strings.Trim(strings.TrimSpace(arg), "'")
			if strings.HasPrefix(part, "Nullable(") || part == "Bool" || part == "Int64" || part == "UInt64" || part == "Float64" {
				continue
			}
			parts = append(parts, part)
		}
		if len(parts) > 0 {
			fields[strings.Join(parts, ".")] = true
		}
	}
	return fields
}

func viewQuery(t *testing.T, name string) string {
	t.Helper()
	for _, v := range views {
		if v.name == name {
			return v.query
		}
	}
	t.Fatalf("view %q not found in views.go", name)
	return ""
}

func TestAnalyticsViewsExtractEveryClassifiedField(t *testing.T) {
	runViews := map[string]bool{}
	for _, name := range []string{"runs", "quiet_stops", "attention_verdicts", "model_calls"} {
		for field := range extractedFields(viewQuery(t, name)) {
			runViews[field] = true
		}
	}
	for field := range analytics.RunFields {
		if !runViews[field] {
			t.Errorf("analytics.RunFields field %q is not extracted by any run view in internal/ingest/views.go", field)
		}
	}

	cliExtracted := extractedFields(viewQuery(t, "cli_commands"))
	for field := range analytics.CLIFields {
		if !cliExtracted[field] {
			t.Errorf("analytics.CLIFields field %q is not extracted by cli_commands in internal/ingest/views.go", field)
		}
	}

	daemonStartExtracted := extractedFields(viewQuery(t, "daemon_starts"))
	for field := range analytics.SampleFields["daemon_start"] {
		if !daemonStartExtracted[field] {
			t.Errorf("analytics.SampleFields[daemon_start] field %q is not extracted by daemon_starts in internal/ingest/views.go", field)
		}
	}

	processExtracted := extractedFields(viewQuery(t, "process_samples"))
	for field := range analytics.SampleFields["process"] {
		trimmed := strings.TrimPrefix(field, "processes.")
		if !processExtracted[trimmed] && !processExtracted[field] {
			t.Errorf("analytics.SampleFields[process] field %q is not extracted by process_samples in internal/ingest/views.go", field)
		}
	}

	appExtracted := extractedFields(viewQuery(t, "app_actions"))
	for event, fields := range analytics.AppFields {
		for field := range fields {
			if !appExtracted[field] {
				t.Errorf("analytics.AppFields[%s] field %q is not extracted by app_actions in internal/ingest/views.go", event, field)
			}
		}
	}
}
