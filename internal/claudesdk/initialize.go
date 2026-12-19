package claudesdk

import "encoding/json"

// initField is one field of the initialize request, named by its manifest row; build gives its value and whether
// the request carries it.
type initField struct {
	row    string
	family string
	build  func(*Options) (any, bool)
}

var initializeTable = []initField{
	{"member:SDKControlInitializeRequest.subtype", "control", initSubtype},
	{"member:SDKControlInitializeRequest.systemPrompt", "spawn", initSystemPrompt},
	{"member:SDKControlInitializeRequest.appendSystemPrompt", "spawn", initAppendSystemPrompt},
	{"member:SDKControlInitializeRequest.excludeDynamicSections", "spawn", initExcludeDynamicSections},
	{"member:SDKControlInitializeRequest.systemPromptSnapshot", "spawn", initSystemPromptSnapshot},
	{"member:SDKControlInitializeRequest.agentProgressSummaries", "background", initAgentProgressSummaries},
	{"member:SDKControlInitializeRequest.agents", "settings", initAgents},
	{"member:SDKControlInitializeRequest.askWhenAutoModeCannotCheck", "permissions", initAskWhenAutoModeCannotCheck},
	{"member:SDKControlInitializeRequest.forwardSubagentText", "spawn", initForwardSubagentText},
	{"member:SDKControlInitializeRequest.hooks", "hooks", initHooks},
	{"member:SDKControlInitializeRequest.jsonSchema", "spawn", initJsonSchema},
	{"member:SDKControlInitializeRequest.mcpServers", "mcp", initMcpServers},
	{"member:SDKControlInitializeRequest.perTaskStopAffordance", "background", initPerTaskStopAffordance},
	{"member:SDKControlInitializeRequest.planModeInstructions", "permissions", initPlanModeInstructions},
	{"member:SDKControlInitializeRequest.plugins", "settings", initPlugins},
	{"member:SDKControlInitializeRequest.promptSuggestions", "spawn", initPromptSuggestions},
	{"member:SDKControlInitializeRequest.sdkMcpServerConfigs", "mcp", initSdkMcpServerConfigs},
	{"member:SDKControlInitializeRequest.sdkMcpServerManifests", "mcp", initSdkMcpServerManifests},
	{"member:SDKControlInitializeRequest.sdkMcpServerManifestsOrigin", "mcp", initSdkMcpServerManifestsOrigin},
	{"member:SDKControlInitializeRequest.sdkMcpServers", "mcp", initSdkMcpServers},
	{"member:SDKControlInitializeRequest.settings", "settings", initSettings},
	{"member:SDKControlInitializeRequest.skills", "settings", initSkills},
	{"member:SDKControlInitializeRequest.supportedDialogKinds", "mcp", initSupportedDialogKinds},
	{"member:SDKControlInitializeRequest.title", "sessions", initTitle},
	{"member:SDKControlInitializeRequest.toolAliases", "spawn", initToolAliases},
}

func initializeRequest(o *Options) []byte {
	var request Record[any]
	for _, f := range initializeTable {
		if v, ok := f.build(o); ok {
			request = append(request, Field[any]{Key: fieldName(f.row), Value: v})
		}
	}
	b, err := json.Marshal(request)
	if err != nil {
		panic("claudesdk: encode the initialize request: " + err.Error())
	}
	return b
}

func fieldName(row string) string {
	for i := len(row) - 1; i >= 0; i-- {
		if row[i] == '.' {
			return row[i+1:]
		}
	}
	return row
}
