package harness

import (
	"os"
	"regexp"
	"strconv"
	"strings"
	"sync"
)

const AgentCredentialEnv = "ATTN_AGENT_CREDENTIAL"

var ApprovedAgentTools = []string{"attn_record", "skill", "ask", "tell", "say", "react", "ask_answer", "ask_pass", "bot_msg"}

func ResolveExecutable(envVar, configured, fallback string) string {
	if v := strings.TrimSpace(configured); v != "" {
		return v
	}
	if envVar != "" {
		if v := strings.TrimSpace(os.Getenv(envVar)); v != "" {
			return v
		}
	}
	return fallback
}

var capabilityEnvNameSanitizer = sync.OnceValue(func() *regexp.Regexp {
	return regexp.MustCompile(`[^A-Za-z0-9]+`)
})

func CapabilityEnv(id ID, suffix string) (bool, bool) {
	up := strings.ToUpper(strings.TrimSpace(id))
	up = capabilityEnvNameSanitizer().ReplaceAllString(up, "_")
	up = strings.Trim(up, "_")
	if up == "" {
		up = "UNKNOWN"
	}
	raw, ok := os.LookupEnv("ATTN_AGENT_" + up + "_" + suffix)
	if !ok {
		return false, false
	}
	value := strings.TrimSpace(strings.ToLower(raw))
	switch value {
	case "1", "true", "yes", "on":
		return true, true
	case "0", "false", "no", "off":
		return false, true
	}
	if parsed, err := strconv.ParseBool(value); err == nil {
		return parsed, true
	}
	return false, false
}

func ApplyCapabilityEnv(id ID, f AdapterFacts) AdapterFacts {
	if v, ok := CapabilityEnv(id, "HOOKS"); ok {
		if v {
			f.Signals.TurnStarts = TurnStartsReported
			f.Signals.ReportsTools = true
		} else {
			f.Signals.TurnStarts = TurnStartsInferred
			f.Signals.ReportsTools = false
			f.Signals.ReportsBackgroundTasks = false
			f.Signals.ReportsSteps = false
		}
	}
	if v, ok := CapabilityEnv(id, "TRANSCRIPT"); ok {
		f.Signals.StopsReadable = v
	}
	if v, ok := CapabilityEnv(id, "CLASSIFIER"); ok {
		f.Signals.StopsClassified = v
	}
	if v, ok := CapabilityEnv(id, "HARNESS_SIGNALS"); ok && !v {
		f.Signals.Titles = TitlesNone
	}
	if v, ok := CapabilityEnv(id, "RESUME"); ok {
		f.Options.Resume = v
	}
	if v, ok := CapabilityEnv(id, "YOLO"); ok {
		f.Options.Yolo = v
	}
	if v, ok := CapabilityEnv(id, "INITIAL_PROMPT"); ok {
		f.Options.InitialPrompt = v
	}
	if v, ok := CapabilityEnv(id, "LAUNCH_INSTRUCTIONS"); ok {
		f.Options.LaunchInstructions = v
	}
	if v, ok := CapabilityEnv(id, "MODEL_PIN"); ok {
		f.Options.ModelPin = v
	}
	if v, ok := CapabilityEnv(id, "EFFORT_PIN"); ok {
		f.Options.EffortPin = v
	}
	return f
}
