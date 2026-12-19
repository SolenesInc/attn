package claudesdk

import (
	"context"
	"encoding/json"
	"fmt"
)

type permissionsState struct{}

// CanUseTool is the canUseTool option: it decides whether the CLI runs a tool call. A nil result is the TypeScript
// callback returning null, after which the SDK writes no answer and the call waits. ctx ends when the CLI cancels the
// ask or the query ends, as the callback's abort signal does.
type CanUseTool func(ctx context.Context, toolName string, input json.RawMessage, options ToolPermissionOptions) (*PermissionResult, error)

// ToolPermissionOptions is what canUseTool receives besides the tool's name and input, under the SDK's names.
type ToolPermissionOptions struct {
	Suggestions             Opt[[]PermissionUpdate] `json:"suggestions,omitzero"`
	BlockedPath             Opt[string]             `json:"blockedPath,omitzero"`
	McpServer               Opt[json.RawMessage]    `json:"mcpServer,omitzero"`
	DecisionReason          Opt[string]             `json:"decisionReason,omitzero"`
	DecisionReasonType      Opt[string]             `json:"decisionReasonType,omitzero"`
	Title                   Opt[string]             `json:"title,omitzero"`
	DisplayName             Opt[string]             `json:"displayName,omitzero"`
	Description             Opt[string]             `json:"description,omitzero"`
	DefaultToNo             Opt[bool]               `json:"defaultToNo,omitzero"`
	NonBlocking             Opt[bool]               `json:"nonBlocking,omitzero"`
	AutoModeUnchecked       Opt[bool]               `json:"autoModeUnchecked,omitzero"`
	SuppressAlwaysAllowRule Opt[bool]               `json:"suppressAlwaysAllowRule,omitzero"`
	ServerPolicyAskOnly     Opt[bool]               `json:"serverPolicyAskOnly,omitzero"`
	ToolUseID               string                  `json:"toolUseID"`
	AgentID                 Opt[string]             `json:"agentID,omitzero"`
	RequestID               string                  `json:"requestId"`
	RequiresUserInteraction Opt[bool]               `json:"requiresUserInteraction,omitzero"`
	MatchedAskRule          Opt[MatchedAskRule]     `json:"matchedAskRule,omitzero"`
}

// MatchedAskRule is the ask rule that forced a prompt, as canUseTool's options carry it.
type MatchedAskRule struct {
	Source      string      `json:"source"`
	ToolName    string      `json:"toolName"`
	RuleContent Opt[string] `json:"ruleContent,omitzero"`
}

// CanUseToolRequest is the CLI's can_use_tool request: it asks whether a tool call may run.
type CanUseToolRequest struct {
	ToolName  string
	ToolInput json.RawMessage
	Options   ToolPermissionOptions
}

type canUseToolWire struct {
	ToolName                string                  `json:"tool_name"`
	McpServer               Opt[json.RawMessage]    `json:"mcp_server"`
	Input                   json.RawMessage         `json:"input"`
	PermissionSuggestions   Opt[[]PermissionUpdate] `json:"permission_suggestions"`
	BlockedPath             Opt[string]             `json:"blocked_path"`
	DecisionReason          Opt[string]             `json:"decision_reason"`
	DecisionReasonType      Opt[string]             `json:"decision_reason_type"`
	SuppressAlwaysAllowRule Opt[bool]               `json:"suppress_always_allow_rule"`
	ServerPolicyAskOnly     Opt[bool]               `json:"server_policy_ask_only"`
	DefaultToNo             Opt[bool]               `json:"default_to_no"`
	NonBlocking             Opt[bool]               `json:"non_blocking"`
	AutoModeUnchecked       Opt[bool]               `json:"auto_mode_unchecked"`
	RequiresUserInteraction Opt[bool]               `json:"requires_user_interaction"`
	MatchedAskRule          Opt[struct {
		Source      string      `json:"source"`
		ToolName    string      `json:"tool_name"`
		RuleContent Opt[string] `json:"rule_content"`
	}] `json:"matched_ask_rule"`
	Title       Opt[string] `json:"title"`
	DisplayName Opt[string] `json:"display_name"`
	ToolUseID   string      `json:"tool_use_id"`
	AgentID     Opt[string] `json:"agent_id"`
	Description Opt[string] `json:"description"`
}

func decodeCanUseTool(id string, request json.RawMessage) (InboundRequest, error) {
	var w canUseToolWire
	if err := json.Unmarshal(request, &w); err != nil {
		return nil, fmt.Errorf("claudesdk: a can_use_tool request: %w", err)
	}
	o := ToolPermissionOptions{
		Suggestions:             w.PermissionSuggestions,
		BlockedPath:             w.BlockedPath,
		McpServer:               w.McpServer,
		DecisionReason:          w.DecisionReason,
		DecisionReasonType:      w.DecisionReasonType,
		Title:                   w.Title,
		DisplayName:             w.DisplayName,
		Description:             w.Description,
		DefaultToNo:             w.DefaultToNo,
		NonBlocking:             w.NonBlocking,
		AutoModeUnchecked:       w.AutoModeUnchecked,
		RequiresUserInteraction: w.RequiresUserInteraction,
		SuppressAlwaysAllowRule: w.SuppressAlwaysAllowRule,
		ServerPolicyAskOnly:     w.ServerPolicyAskOnly,
		ToolUseID:               w.ToolUseID,
		AgentID:                 w.AgentID,
		RequestID:               id,
	}
	if rule, ok := w.MatchedAskRule.Get(); ok {
		o.MatchedAskRule = Value(MatchedAskRule{Source: rule.Source, ToolName: rule.ToolName, RuleContent: rule.RuleContent})
	}
	return CanUseToolRequest{ToolName: w.ToolName, ToolInput: w.Input, Options: o}, nil
}

func (CanUseToolRequest) Subtype() string { return "can_use_tool" }

func (CanUseToolRequest) Callback() string { return "canUseTool" }

// Input is canUseTool's arguments: the tool's name, its input and the options.
func (r CanUseToolRequest) Input() json.RawMessage {
	b, err := json.Marshal(CanUseToolArgs{ToolName: r.ToolName, Input: r.ToolInput, Options: r.Options})
	if err != nil {
		panic("claudesdk: encode canUseTool's arguments: " + err.Error())
	}
	return b
}

// CanUseToolArgs is canUseTool's arguments in one JSON object, as InboundRequest.Input gives them.
type CanUseToolArgs struct {
	ToolName string                `json:"toolName"`
	Input    json.RawMessage       `json:"input"`
	Options  ToolPermissionOptions `json:"options"`
}

// Response is the callback's answer with toolUseID set to the request's tool_use_id.
func (r CanUseToolRequest) Response(answer json.RawMessage) (json.RawMessage, error) {
	var result Record[json.RawMessage]
	if err := json.Unmarshal(answer, &result); err != nil {
		return nil, fmt.Errorf("claudesdk: canUseTool answers with an object: %w", err)
	}
	id, _ := json.Marshal(r.Options.ToolUseID)
	for i, f := range result {
		if f.Key == "toolUseID" {
			result[i].Value = id
			return json.Marshal(result)
		}
	}
	return json.Marshal(append(result, Field[json.RawMessage]{Key: "toolUseID", Value: id}))
}

// PermissionResult is canUseTool's answer: allow, with the input to run and rules to add, or deny, with the message
// Claude reads and whether the turn stops.
type PermissionResult struct {
	Behavior               PermissionBehavior                    `json:"behavior"`
	UpdatedInput           json.RawMessage                       `json:"updatedInput,omitempty"`
	UpdatedPermissions     Opt[[]PermissionUpdate]               `json:"updatedPermissions,omitzero"`
	Message                Opt[string]                           `json:"message,omitzero"`
	Interrupt              Opt[bool]                             `json:"interrupt,omitzero"`
	ToolUseID              Opt[string]                           `json:"toolUseID,omitzero"`
	DecisionClassification Opt[PermissionDecisionClassification] `json:"decisionClassification,omitzero"`
}

type PermissionBehavior string

const (
	PermissionAllow PermissionBehavior = "allow"
	PermissionDeny  PermissionBehavior = "deny"
	PermissionAsk   PermissionBehavior = "ask"
)

// PermissionDecisionClassification says who decided an answer: user_temporary, user_permanent, user_reject or
// config.
type PermissionDecisionClassification string

// PermissionUpdate changes the session's permissions: Type addRules, replaceRules or removeRules with Rules and
// Behavior, setMode with Mode, addDirectories or removeDirectories with Directories.
type PermissionUpdate struct {
	Type        string                      `json:"type"`
	Rules       Opt[[]PermissionRuleValue]  `json:"rules,omitzero"`
	Behavior    Opt[PermissionBehavior]     `json:"behavior,omitzero"`
	Mode        Opt[PermissionMode]         `json:"mode,omitzero"`
	Directories Opt[[]string]               `json:"directories,omitzero"`
	Destination PermissionUpdateDestination `json:"destination"`
}

type PermissionRuleValue struct {
	ToolName    string      `json:"toolName"`
	RuleContent Opt[string] `json:"ruleContent,omitzero"`
}

// PermissionUpdateDestination is where a PermissionUpdate is kept: userSettings, projectSettings, localSettings,
// session or cliArg.
type PermissionUpdateDestination string
