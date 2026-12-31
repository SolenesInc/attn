package store

import (
	"os"
	"regexp"
	"strings"
	"testing"
)

func TestEverySchemaTableIsClassifiedForHomeMove(t *testing.T) {
	raw, err := os.ReadFile("schema.sql")
	if err != nil {
		t.Fatal(err)
	}
	sqlText := string(raw)
	if strings.Contains(strings.ToUpper(sqlText), "WITHOUT ROWID") {
		t.Fatalf("schema.sql declares a WITHOUT ROWID table; SQLite update hooks never fire for WITHOUT ROWID tables")
	}

	homeTables := map[string]bool{
		"analytics_builds":                  true,
		"analytics_outbox":                  true,
		"analytics_sequences":               true,
		"approval_rules":                    true,
		"artifact_versions":                 true,
		"artifacts":                         true,
		"ask_amendments":                    true,
		"ask_command_runs":                  true,
		"ask_references":                    true,
		"asks":                              true,
		"attachments":                       true,
		"attndoc_sidecar":                   true,
		"attndoc_sidecar_ops":               true,
		"bot_messages":                      true,
		"bot_memory":                        true,
		"bot_skill_files":                   true,
		"bot_skill_versions":                true,
		"bot_versions":                      true,
		"bots":                              true,
		"authors":                           true,
		"automation_continuity_bindings":    true,
		"automation_definition_versions":    true,
		"automation_definitions":            true,
		"automation_guard_checks":           true,
		"automation_occurrences":            true,
		"automation_provider_cursors":       true,
		"automation_review_request_edges":   true,
		"automation_runs":                   true,
		"chat_last_reads":                   true,
		"code_nav_setups":                   true,
		"command_usage":                     true,
		"crew_members":                      true,
		"delegation_operations":             true,
		"delegation_preference_revisions":   true,
		"desktop_panes":                     true,
		"desktops":                          true,
		"document_collections":              true,
		"drafts":                            true,
		"file_activity":                     true,
		"garden_seed_artifact_observations": true,
		"garden_seed_event_receipts":        true,
		"garden_seed_event_sources":         true,
		"garden_seed_watches":               true,
		"github_hosts":                      true,
		"held_phone_pushes":                 true,
		"inbox_delivery":                    true,
		"inbox_doorbells":                   true,
		"inbox_items":                       true,
		"jobs":                              true,
		"kept_chat_logs":                    true,
		"kept_conversation_pins":            true,
		"kept_conversations":                true,
		"launch_desktops":                   true,
		"live_doc_ops":                      true,
		"live_docs":                         true,
		"markdown_annotation_drafts":        true,
		"model_calls":                       true,
		"module_command_runs":               true,
		"notebook_folders":                  true,
		"notice_runs":                       true,
		"notifications":                     true,
		"clients":                           true,
		"peer_messages":                     true,
		"phone_pairings":                    true,
		"phone_push_bells":                  true,
		"plan_reviews":                      true,
		"pr_interactions":                   true,
		"profile_migration":                 true,
		"profile_settings":                  true,
		"profiles":                          true,
		"prs":                               true,
		"pull_request_watches":              true,
		"quick_captures":                    true,
		"recent_locations":                  true,
		"repos":                             true,
		"repository_choices":                true,
		"review_comments":                   true,
		"review_viewed_files":               true,
		"reviewer_sessions":                 true,
		"reviews":                           true,
		"schema_migrations":                 true,
		"secrets":                           true,
		"seed_waits":                        true,
		"sent_phone_pushes":                 true,
		"session_exit_screens":              true,
		"session_files":                     true,
		"session_focus":                     true,
		"session_launches":                  true,
		"session_message_positions":         true,
		"session_pull_requests":             true,
		"session_routings":                  true,
		"session_runtime":                   true,
		"session_teardown_tombstones":       true,
		"sessions":                          true,
		"settings":                          true,
		"tasks":                             true,
		"terminal_bindings":                 true,
		"terminal_open_commands":            true,
		"terminal_views":                    true,
		"update_requests":                   true,
		"update_run_outposts":               true,
		"update_runs":                       true,
		"vents":                             true,
	}

	tableRe := regexp.MustCompile(`(?m)^CREATE TABLE "?([A-Za-z0-9_]+)"?`)
	schemaTables := map[string]bool{}
	for _, match := range tableRe.FindAllStringSubmatch(sqlText, -1) {
		name := match[1]
		if strings.HasPrefix(name, "sqlite_") {
			continue
		}
		schemaTables[name] = true
	}

	for _, name := range legacyMachineTables {
		if schemaTables[name] {
			t.Errorf("machine-local table %q must live in machine.db, not home.db schema.sql", name)
		}
	}
	fenceSet := map[string]bool{}
	for _, name := range writesAFenceAllows {
		if !schemaTables[name] {
			t.Errorf("writesAFenceAllows lists %q which is not in schema.sql", name)
		}
		fenceSet[name] = true
	}
	for name := range homeTables {
		if !schemaTables[name] {
			t.Errorf("homeTables lists %q which is no longer in schema.sql", name)
		}
		if fenceSet[name] {
			t.Errorf("table %q is in both homeTables and writesAFenceAllows", name)
		}
	}
	for name := range schemaTables {
		if fenceSet[name] || homeTables[name] {
			continue
		}
		t.Errorf("table %q in schema.sql is unclassified: add it to writesAFenceAllows (if daemon bookkeeping) or homeTables in home_move_test.go", name)
	}
}
