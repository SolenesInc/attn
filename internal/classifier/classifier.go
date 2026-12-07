package classifier

import (
	"encoding/json"
	"fmt"
	"regexp"
	"strings"
	"sync"

	"github.com/victorarias/attn/internal/prompts"
)

const VerdictParked = "parked"

const VerdictSchema = `{"type":"object","properties":{"verdict":{"type":"string","enum":["WAITING","DONE","PARKED"]}},"required":["verdict"],"additionalProperties":false}`

func ComposeYieldInput(lastMessage string, runningBackgroundTasks []string) string {
	return fmt.Sprintf(
		"%s\n\n[harness facts] Still running when the turn ended: %s.",
		lastMessage,
		strings.Join(runningBackgroundTasks, "; "),
	)
}

const MaxTurns = 2

var verdictLineRegex = sync.OnceValue(func() *regexp.Regexp {
	return regexp.MustCompile(`(?i)^\s*(?:VERDICT\s*[:=]\s*)?(WAITING_INPUT|WAITING|DONE|IDLE|PARKED)(?:\s*(?:[-:]\s+.*|\([^)]*\)|[.!?]))?\s*$`)
})

const classifierLogSnippetMaxChars = 600

func BuildPrompt(text string) string {
	return prompts.RenderText("turn-classifier", "classify", prompts.Values{"message": text})
}

func parseVerdictToken(value string) (string, bool) {
	match := verdictLineRegex().FindStringSubmatch(strings.TrimSpace(value))
	if len(match) < 2 {
		return "", false
	}

	switch strings.ToUpper(match[1]) {
	case "WAITING", "WAITING_INPUT":
		return "waiting_input", true
	case "DONE", "IDLE":
		return "idle", true
	case "PARKED":
		return VerdictParked, true
	default:
		return "", false
	}
}

func parseVerdictFromValue(value any) (string, bool) {
	switch typed := value.(type) {
	case string:
		return parseVerdictToken(typed)
	case map[string]any:
		for _, key := range []string{"verdict", "state", "status"} {
			if raw, ok := typed[key]; ok {
				if result, ok := parseVerdictFromValue(raw); ok {
					return result, true
				}
			}
		}
		if raw, ok := typed["classification"]; ok {
			if result, ok := parseVerdictFromValue(raw); ok {
				return result, true
			}
		}
		if raw, ok := typed["needs_input"]; ok {
			if needsInput, ok := raw.(bool); ok {
				if needsInput {
					return "waiting_input", true
				}
				return "idle", true
			}
		}
	}
	return "", false
}

func parseVerdictFromJSONResponse(response string) (string, bool) {
	trimmed := strings.TrimSpace(response)
	if trimmed == "" {
		return "", false
	}

	var parsed any
	if err := json.Unmarshal([]byte(trimmed), &parsed); err == nil {
		return parseVerdictFromValue(parsed)
	}

	result, found := "", false
	for rest := trimmed; ; {
		start := strings.Index(rest, "{")
		if start < 0 {
			break
		}
		rest = rest[start:]
		decoder := json.NewDecoder(strings.NewReader(rest))
		var object map[string]any
		if err := decoder.Decode(&object); err != nil {
			rest = rest[1:]
			continue
		}
		if verdict, ok := parseVerdictFromValue(object); ok {
			result, found = verdict, true
		}
		rest = rest[decoder.InputOffset():]
	}
	return result, found
}

func parseVerdictFromResponse(response string) (string, bool) {
	if result, ok := parseVerdictFromJSONResponse(response); ok {
		return result, true
	}

	for _, line := range strings.Split(strings.TrimSpace(response), "\n") {
		trimmed := strings.TrimSpace(line)
		if trimmed == "" {
			continue
		}
		if result, ok := parseVerdictToken(trimmed); ok {
			return result, true
		}
	}

	return "", false
}

func truncateForLog(value string, maxChars int) string {
	if maxChars <= 0 || len(value) <= maxChars {
		return value
	}
	return value[:maxChars] + "...(truncated)"
}

func ParseVerdict(structuredOutput json.RawMessage) (string, bool) {
	if len(structuredOutput) == 0 {
		return "", false
	}
	result, ok := parseVerdictFromJSONResponse(string(structuredOutput))
	if ok {
		DefaultLogger("classifier: parsed result from structured output: %s", result)
	}
	return result, ok
}

func ParseVerdictText(text string) (string, bool) {
	return parseVerdictFromResponse(text)
}

func TruncateForLog(value string) string {
	return truncateForLog(value, classifierLogSnippetMaxChars)
}

type LogFunc func(format string, args ...interface{})

var DefaultLogger LogFunc = func(format string, args ...interface{}) {}

func SetLogger(fn LogFunc) {
	DefaultLogger = fn
}
