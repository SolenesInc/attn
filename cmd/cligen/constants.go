package main

import (
	"fmt"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/ask"
	"github.com/victorarias/attn/internal/automation"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/crew"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/files"
	"github.com/victorarias/attn/internal/filetypes"
	"github.com/victorarias/attn/internal/fsdoc"
	"github.com/victorarias/attn/internal/garden"
	attngit "github.com/victorarias/attn/internal/git"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/harness/builtinfacts"
	"github.com/victorarias/attn/internal/inbox"
	"github.com/victorarias/attn/internal/livedoc"
	"github.com/victorarias/attn/internal/prompts"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessioncost"
	"github.com/victorarias/attn/internal/sessionref"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/shortid"
	"github.com/victorarias/attn/internal/whatsnew"
)

type named[T any] struct {
	rust  string
	value T
}

func writeConstants(out *strings.Builder) {
	for _, c := range []named[string]{
		{"BROUGHT_FILES_FOLDER", files.FolderName + "/" + files.HeldName},
		{"EDGE_BLOCKS", garden.EdgeBlocks},
		{"EDGE_PART_OF", garden.EdgePartOf},
		{"EDGE_SOWN_FROM", garden.EdgeSownFrom},
		{"EDGE_DISCOVERED_FROM", garden.EdgeDiscoveredFrom},
		{"EDGE_RELATES_TO", garden.EdgeRelatesTo},
		{"STATUS_PLANTED", garden.StatusPlanted},
		{"STATUS_GROWING", garden.StatusGrowing},
		{"STATUS_HARVESTED", garden.StatusHarvested},
		{"STATUS_WITHERED", garden.StatusWithered},
		{"STATUS_PARKED", garden.StatusParked},
		{"NOTE_KIND_NOTE", garden.NoteKindNote},
		{"NOTE_KIND_HANDOFF", garden.NoteKindHandoff},
		{"NOTE_KIND_ATTACH", garden.NoteKindAttach},
		{"NOTE_KIND_DETACH", garden.NoteKindDetach},
		{"CHECK_OPEN", string(garden.CheckOpen)},
		{"CHECK_REPORTED", string(garden.CheckReported)},
		{"CHECK_CONFIRMED", string(garden.CheckConfirmed)},
		{"CHECK_REJECTED", string(garden.CheckRejected)},
		{"CHECK_VERB_ADD", string(garden.CheckVerbAdd)},
		{"CHECK_VERB_EDIT", string(garden.CheckVerbEdit)},
		{"CHECK_VERB_REPORT", string(garden.CheckVerbReport)},
		{"CLIENT_KIND_NATIVE_APP", protocol.ClientKindNativeApp},
		{"ERROR_CODE_CONFLICT", protocol.ErrorCodeConflict},
		{"ERROR_CODE_UNDECLARED_COLLECTION", protocol.ErrorCodeUndeclaredCollection},
		{"ERROR_CODE_INVALID_QUERY", protocol.ErrorCodeInvalidQuery},
		{"ERROR_CODE_COLLECTION_UNDEFINED", protocol.ErrorCodeCollectionUndefined},
		{"ERROR_CODE_COLLECTION_REDECLARED", protocol.ErrorCodeCollectionRedeclared},
		{"ERROR_CODE_UNAUTHORIZED_CLIENT", protocol.ErrorCodeUnauthorizedClient},
		{"REFUSAL_CONFLICT", string(protocol.RefusalConflict)},
		{"REFUSAL_INVALID_INPUT", string(protocol.RefusalInvalidInput)},
		{"REFUSAL_LIMIT", string(protocol.RefusalLimit)},
		{"REFUSAL_NOT_FOUND", string(protocol.RefusalNotFound)},
		{"REFUSAL_NOT_TENDER", string(protocol.RefusalNotTender)},
		{"REFUSAL_UNCLASSIFIED", string(protocol.RefusalUnclassified)},
		{"REFUSAL_WRONG_STATE", string(protocol.RefusalWrongState)},
		{"STATE_LAUNCHING", protocol.StateLaunching},
		{"STATE_WORKING", protocol.StateWorking},
		{"STATE_PENDING_APPROVAL", protocol.StatePendingApproval},
		{"STATE_WAITING_INPUT", protocol.StateWaitingInput},
		{"STATE_IDLE", protocol.StateIdle},
		{"STATE_UNKNOWN", protocol.StateUnknown},
		{"STATE_SCHEDULED", protocol.StateScheduled},
		{"QUICK_CAPTURE_MAILBOX_SESSION", string(protocol.QuickCaptureMailboxKindSession)},
		{"ATTACHMENT_OWNER_QUICK_CAPTURE", string(protocol.AttachmentOwnerKindQuickCapture)},
		{"SHARED_CODEX_RESTART_PENDING", string(protocol.SharedCodexRestartPending)},
		{"SHARED_CODEX_RESTART_RESTARTING", string(protocol.SharedCodexRestartRestarting)},
		{"SHARED_CODEX_RESTART_FAILED", string(protocol.SharedCodexRestartFailed)},
		{"SERVER_CALLER_PREFIX", harness.ServerCallerPrefix},
		{"ID_ALPHABET", shortid.Alphabet},
		{"SESSION_SHORT_ID_PREFIX", sessionref.Prefix},
		{"WHATS_NEW_RELEASE", whatsnew.Release},
		{"WHATS_NEW_BANNER", whatsnew.Banner},
		{"CREW_KEY_REF_PREFIX", crew.KeyRefPrefix},
		{"AGENT_MSG_STATUS_NOTIFIED", string(protocol.AgentMsgStatusNotified)},
		{"AGENT_MSG_STATUS_QUEUED", string(protocol.AgentMsgStatusQueued)},
		{"LAUNCH_DESKTOP_KIND_AUTOMATION", string(protocol.LaunchDesktopKindAutomation)},
		{"DOC_OP_EQ", string(docstore.OpEq)},
		{"DOC_OP_LT", string(docstore.OpLt)},
		{"DOC_OP_LTE", string(docstore.OpLte)},
		{"DOC_OP_GT", string(docstore.OpGt)},
		{"DOC_OP_GTE", string(docstore.OpGte)},
		{"BROWSER_TILE_ID", protocol.BrowserTileID},
		{"AUTOMATION_API_VERSION", automation.APIVersion},
		{"SESSION_COST_PRICE_PREFIX", sessioncost.SessionCostPricePrefix},
		{"SESSION_COST_BILLED_AS_PREFIX", sessioncost.SessionCostBilledAsPrefix},
		{"CODEX_AUTO_REVIEW_ALIAS", sessioncost.CodexAutoReviewAlias},
		{"CODEX_AUTO_REVIEW_DEFAULT", sessioncost.DefaultBilledAs(sessioncost.CodexAutoReviewAlias)},
	} {
		fmt.Fprintf(out, "pub const %s: &str = %s;\n", c.rust, rustString(c.value))
	}
	out.WriteByte('\n')
	for _, c := range []named[int64]{
		{"MAX_SOCKET_FRAME_BYTES", protocol.MaxSocketFrameBytes},
		{"MODEL_CALL_LOG_NEWEST", protocol.ModelCallLogNewest},
		{"AGENT_MESSAGE_MAX_CHARS", protocol.AgentMessageMaxChars},
		{"ASK_MAX_IMAGE_BYTES", ask.MaxImageBytes},
		{"ASK_MAX_MARKDOWN_BYTES", ask.MaxMarkdownBytes},
		{"PROFILE_INSTRUCTIONS_MAX_BYTES", protocol.ProfileInstructionsMaxBytes},
		{"INBOX_DEFAULT_LIMIT", inbox.DefaultInboxLimit},
		{"INBOX_MAX_LIMIT", inbox.MaxInboxLimit},
		{"SEARCH_DEFAULT_RESULTS", garden.DefaultSearchResults},
		{"SEARCH_MAX_RESULTS", garden.MaxSearchResults},
		{"DEFAULT_STALE_WINDOW_SECONDS", int64(garden.DefaultStaleWindow.Seconds())},
		{"ID_BODY_LEN", shortid.BodyLen},
		{"MAX_SLUG_CHARS", garden.MaxSlugChars},
		{"MAX_SLUG_WORDS", garden.MaxSlugWords},
		{"MAX_TITLE_CHARS", garden.MaxTitleChars},
		{"MAX_BODY_BYTES", garden.MaxBodyBytes},
		{"MAX_NOTE_BYTES", garden.MaxNoteBytes},
		{"MAX_CHECKS_PER_SEED", garden.MaxChecksPerSeed},
		{"MAX_CHECK_TEXT_CHARS", garden.MaxCheckTextChars},
		{"MAX_CHECK_SUMMARY_CHARS", garden.MaxCheckSummaryChars},
		{"MAX_BED_NAME_CHARS", garden.MaxBedNameChars},
		{"MAX_BED_NOTE_CHARS", garden.MaxBedNoteChars},
		{"MAX_PULSE_CHARS", garden.MaxPulseChars},
		{"DOC_DEFAULT_LIMIT", docstore.DefaultLimit},
		{"DOC_MAX_LIMIT", docstore.MaxLimit},
		{"DOC_FIRST_REV", docstore.FirstRev},
		{"DOC_EXPECT_ABSENT", docstore.ExpectAbsent},
		{"MAX_TRUSTED_APP_WS_READ_BYTES", protocol.MaxTrustedAppWebSocketReadBytes},
		{"MAX_KITTY_IMAGE_BYTES", protocol.MaxKittyImageBytes},
		{"MAX_GARDEN_LOOKUP_IDS", protocol.MaxGardenLookupIDs},
		{"MAX_ICON_SVG_BYTES", crew.MaxIconSVGBytes},
		{"MAX_EDITOR_TILE_FILE_BYTES", fsdoc.MaxFileSize},
		{"LIVE_DOC_WRITE_OUT_DELAY_MS", livedoc.WriteOutDelay.Milliseconds()},
		{"BINARY_FRAME_PTY_OUTPUT", int64(protocol.BinaryFrameTypePtyOutput)},
		{"BINARY_FRAME_KITTY_IMAGE", int64(protocol.BinaryFrameTypeKittyImage)},
		{"BINARY_FRAME_COURIER", int64(protocol.BinaryFrameTypeCourier)},
		{"BINARY_FRAME_CHAT_ROWS", int64(protocol.BinaryFrameTypeChatRows)},
		{"KITTY_IMAGE_FORMAT_RGB", int64(protocol.KittyImageFormatCodeRGB)},
		{"KITTY_IMAGE_FORMAT_RGBA", int64(protocol.KittyImageFormatCodeRGBA)},
		{"KITTY_IMAGE_FORMAT_GRAY_ALPHA", int64(protocol.KittyImageFormatCodeGrayAlpha)},
		{"KITTY_IMAGE_FORMAT_GRAY", int64(protocol.KittyImageFormatCodeGray)},
	} {
		fmt.Fprintf(out, "pub const %s: i64 = %d;\n", c.rust, c.value)
	}
	out.WriteByte('\n')
	checkVerbs := make([]string, len(garden.CheckVerbs))
	for i, verb := range garden.CheckVerbs {
		checkVerbs[i] = string(verb)
	}
	for _, c := range []named[[]string]{
		{"LINKABLE_KINDS", garden.LinkableKinds},
		{"ROUTING_OVERRIDE_ENV", config.RoutingOverrideEnv()},
		{"ENTRY_KINDS", garden.EntryKinds},
		{"CHECK_VERBS", checkVerbs},
		{"BED_VERBS", garden.BedVerbs},
		{"GIT_REPOSITORY_ENV", attngit.RepositoryEnv},
		{"ASK_SHELLS", ask.CodeBlockShells},
		{"OPENAI_BILLING_MODELS", sessioncost.OpenAIBillingModels},
		{"MARKDOWN_FILE_TYPES", filetypes.Markdown},
		{"TEXT_FILE_TYPES", filetypes.Text},
		{"TEXT_FILE_NAMES", filetypes.TextNames},
		{"SCRIPT_FILE_TYPES", filetypes.Scripts},
		{"DOCUMENT_FILE_TYPES", filetypes.SystemDocuments},
		{"IMAGE_FILE_TYPES", filetypes.Images()},
		{"VIDEO_FILE_TYPES", filetypes.Videos()},
		{"PLAYER_FILE_TYPES", filetypes.Playable()},
	} {
		items := make([]string, len(c.value))
		for i, item := range c.value {
			items[i] = rustString(item)
		}
		fmt.Fprintf(out, "pub const %s: &[&str] = &[%s];\n", c.rust, strings.Join(items, ", "))
	}
	var callers []string
	for _, c := range builtinfacts.CallerEnvs() {
		callers = append(callers, "("+rustString(c.Scope)+", "+rustString(c.Conversation)+")")
	}
	fmt.Fprintf(out, "pub const SERVER_CALLER_ENVS: &[(&str, &str)] = &[%s];\n", strings.Join(callers, ", "))
	out.WriteString("\npub struct GardenLifecycleMove {\n    pub verb: &'static str,\n    pub to: &'static str,\n    pub from: &'static [&'static str],\n    pub claims: bool,\n}\n\npub const GARDEN_LIFECYCLE_MOVES: &[GardenLifecycleMove] = &[\n")
	for _, move := range garden.LifecycleMoves() {
		from := make([]string, len(move.From))
		for i, status := range move.From {
			from[i] = rustString(status)
		}
		fmt.Fprintf(out, "    GardenLifecycleMove { verb: %s, to: %s, from: &[%s], claims: %t },\n",
			rustString(string(move.Verb)), rustString(move.To), strings.Join(from, ", "), move.Claims)
	}
	out.WriteString("];\n\n")
}

func writeSettings(out *strings.Builder) {
	out.WriteString("pub struct Setting {\n    pub key: &'static str,\n    pub machine: bool,\n    pub secret: bool,\n    pub default: &'static str,\n}\n\n")
	out.WriteString("pub struct Feature {\n    pub key: &'static str,\n    pub name: &'static str,\n    pub summary: &'static str,\n    pub note: &'static str,\n    pub group: &'static str,\n    pub timing: &'static str,\n    pub stage: &'static str,\n    pub applies: &'static str,\n    pub search: &'static str,\n}\n\n")
	out.WriteString("pub const SETTINGS: &[Setting] = &[\n")
	for _, s := range setting.All() {
		fmt.Fprintf(out, "    Setting { key: %s, machine: %t, secret: %t, default: %s },\n",
			rustString(s.Key), s.Class == setting.Machine, s.Kind == setting.Secret, rustString(s.Default))
	}
	out.WriteString("];\n\npub const FEATURES: &[Feature] = &[\n")
	for _, s := range setting.Features() {
		fmt.Fprintf(out, "    Feature { key: %s, name: %s, summary: %s, note: %s, group: %s, timing: %s, stage: %s, applies: %s, search: %s },\n",
			rustString(s.Key), rustString(s.Name), rustString(s.Summary), rustString(s.Note), rustString(string(s.Group)), rustString(s.Applies.Timing()), rustString(s.Stage.String()), rustString(string(s.Applies)), rustString(s.Search))
	}
	out.WriteString("];\n\n")
	out.WriteString("pub struct AttnStackLeaf {\n    pub name: &'static str,\n    pub description: &'static str,\n}\n\npub const ATTN_STACK: &[AttnStackLeaf] = &[\n")
	for _, leaf := range prompts.AttnStack() {
		fmt.Fprintf(out, "    AttnStackLeaf { name: %s, description: %s },\n", rustString(leaf.Name), rustString(leaf.Description))
	}
	out.WriteString("];\n\n")
}

func writePrintableRanges(out *strings.Builder) {
	var ranges [][2]rune
	for r := rune(0); r <= 0x10ffff; r++ {
		if !strconv.IsPrint(r) {
			continue
		}
		if last := len(ranges) - 1; last >= 0 && ranges[last][1] == r-1 {
			ranges[last][1] = r
			continue
		}
		ranges = append(ranges, [2]rune{r, r})
	}
	out.WriteString("pub const GO_PRINTABLE_RANGES: &[(u32, u32)] = &[\n")
	for _, printable := range ranges {
		fmt.Fprintf(out, "    (0x%x, 0x%x),\n", printable[0], printable[1])
	}
	out.WriteString("];\n")
}
