package claudesdk

import (
	"encoding/json"
	"slices"
	"strings"
)

// ClaimOptions is the SDK's ClaimOptions: the per-session half of Options that a claim binds a prewarmed spare to.
// Cwd is absolute; the driver resolves a relative one against its own folder, as the SDK does.
type ClaimOptions struct {
	Cwd                   string                       `json:"cwd"`
	Env                   Opt[Record[string]]          `json:"env,omitzero"`
	AdditionalDirectories Opt[[]string]                `json:"additionalDirectories,omitzero"`
	Model                 Opt[string]                  `json:"model,omitzero"`
	PermissionMode        Opt[string]                  `json:"permissionMode,omitzero"`
	MaxThinkingTokens     Null[int64]                  `json:"maxThinkingTokens,omitzero"`
	Settings              Opt[json.RawMessage]         `json:"settings,omitzero"`
	AppendSystemPrompt    Opt[string]                  `json:"appendSystemPrompt,omitzero"`
	Title                 Opt[string]                  `json:"title,omitzero"`
	Agents                Opt[Record[AgentDefinition]] `json:"agents,omitzero"`
}

// Claim is SpareProcess.claim(): it binds the parked spare to the session ClaimOptions names. The prompt follows as
// Send and EndInput events.
type Claim struct {
	At      int64
	Options ClaimOptions
}

func (e Claim) when() int64 { return e.At }

// ClaimedRef is the Ref of the Resolve that settles SpareProcess.claimed: its Value is a Claimed, or Err a ClaimError
// or, when the query ends with the claim under way, the error of a call left waiting (Unanswered).
const ClaimedRef = "claimed"

// Claimed is what SpareProcess.claimed resolves with.
type Claimed struct {
	Cwd           string       `json:"cwd"`
	SessionID     string       `json:"sessionId"`
	ParkedMs      Opt[float64] `json:"parkedMs,omitzero"`
	SdkMcpSettled bool         `json:"sdkMcpSettled"`
}

// ClaimError is why SpareProcess.claimed rejected: Reason is the code a host branches on, such as spare_closed or
// env_key_not_claimable, and Refused says the CLI refused claim_session. Claim is the Claimed of a session that the
// CLI did bind, when what failed is an option sent beside it.
type ClaimError struct {
	Reason  string          `json:"reason"`
	Message string          `json:"message,omitzero"`
	Refused bool            `json:"refused,omitzero"`
	Claim   json.RawMessage `json:"claim,omitzero"`
}

func (e *ClaimError) Error() string {
	if e.Message != "" {
		return e.Message
	}
	return e.Reason
}

func (e *ClaimError) Kind() ErrorKind {
	fields := Record[any]{{Key: "reason", Value: e.Reason}}
	if e.Refused {
		fields = append(fields, Field[any]{Key: "errorClass", Value: "control_request_failed"})
	}
	if e.Claim != nil {
		return ErrorKind{Name: "TelemetrySafeError", Fields: append(fields, Field[any]{Key: "claim", Value: e.Claim})}
	}
	return ErrorKind{Name: "Error", Fields: fields}
}

// ClaimHookSettingsError is claim() refusing a settings overlay with a key that governs hooks; nothing is sent and the
// spare stays parked.
type ClaimHookSettingsError struct{ Key string }

func (e *ClaimHookSettingsError) Error() string {
	return "claudesdk: a claim's settings cannot carry " + e.Key + "; give it to prewarm() in Options.settings"
}

func (*ClaimHookSettingsError) Kind() ErrorKind { return ErrorKind{Name: "TelemetrySafeError"} }

// claimHookKeys are the settings keys sdk.d.ts 0.3.353 says a claim refuses (ClaimOptions.settings).
var claimHookKeys = []string{"hooks", "disableAllHooks", "allowManagedHooksOnly", "allowedHttpHookUrls", "httpHookAllowedEnvVars"}

// CheckClaim refuses ClaimOptions that claim() throws on before it sends anything.
func CheckClaim(o ClaimOptions) error {
	settings, ok := o.Settings.Get()
	if !ok {
		return nil
	}
	var keys map[string]json.RawMessage
	_ = json.Unmarshal(settings, &keys)
	for _, key := range claimHookKeys {
		if _, ok := keys[key]; ok {
			return &ClaimHookSettingsError{Key: key}
		}
	}
	return nil
}

// PreparePrewarm is Prepare for prewarm(): startup()'s launch with --await-claim after every other flag.
func PreparePrewarm(o Options, hostEnv []string) (Launch, error) {
	o.awaitClaim = true
	return prepare(o, hostEnv, true)
}

func argvAwaitClaim(o *Options) []string {
	if !o.awaitClaim {
		return nil
	}
	return []string{"--await-claim"}
}

type ClaimSessionRequest struct {
	Cwd                   string                       `json:"cwd"`
	IncludeInitialize     bool                         `json:"include_initialize"`
	SdkMcpServers         []string                     `json:"sdk_mcp_servers"`
	AppendSystemPrompt    Opt[string]                  `json:"append_system_prompt,omitzero"`
	PermissionMode        Opt[string]                  `json:"permission_mode,omitzero"`
	Env                   Opt[Record[string]]          `json:"env,omitzero"`
	AdditionalDirectories Opt[[]string]                `json:"additional_directories,omitzero"`
	Title                 Opt[string]                  `json:"title,omitzero"`
	Agents                Opt[Record[AgentDefinition]] `json:"agents,omitzero"`
}

func (ClaimSessionRequest) Subtype() string { return "claim_session" }

const (
	claimRefs        = "claim/"
	claimSettingsRef = claimRefs + "settings"
	claimSessionRef  = claimRefs + "session"
	claimModelRef    = claimRefs + "model"
	claimThinkingRef = claimRefs + "thinking"
)

type spareState struct {
	Parked  bool            `json:"parked,omitzero"`
	Claimed bool            `json:"claimed,omitzero"`
	Waits   []string        `json:"waits,omitzero"`
	Holds   []string        `json:"holds,omitzero"`
	Result  json.RawMessage `json:"result,omitzero"`
	Refusal *ClaimError     `json:"refusal,omitzero"`
	Settled bool            `json:"settled,omitzero"`
}

func (sp spareState) holdsPrompt() bool { return len(sp.Holds) > 0 }

// claim writes the overlay ahead of claim_session, then the model and thinking budget behind it
// (lifecycle/spare-claim-settings, spare-claim-model, spare-claim-max-thinking-tokens).
func (s *State) claim(ev Claim, to Effects) {
	sp := &s.d.Lifecycle.Spare
	if !sp.Parked || sp.Claimed || s.d.Lifecycle.Closing {
		return
	}
	sp.Claimed = true
	s.touch()
	o := ev.Options
	if settings, ok := o.Settings.Get(); ok {
		sp.Waits = append(sp.Waits, claimSettingsRef)
		sp.Holds = append(sp.Holds, claimSettingsRef, claimSessionRef)
		s.call(Call{At: ev.At, Ref: claimSettingsRef, Request: ApplyFlagSettingsRequest{Settings: settings}}, to)
	}
	sp.Waits = append(sp.Waits, claimSessionRef)
	s.call(Call{At: ev.At, Ref: claimSessionRef, Request: ClaimSessionRequest{
		Cwd: o.Cwd, IncludeInitialize: true, SdkMcpServers: append([]string{}, s.d.Mcp.SdkServers...),
		AppendSystemPrompt: o.AppendSystemPrompt, PermissionMode: o.PermissionMode, Env: o.Env,
		AdditionalDirectories: o.AdditionalDirectories, Title: o.Title, Agents: o.Agents,
	}}, to)
	if model, ok := o.Model.Get(); ok {
		sp.Waits = append(sp.Waits, claimModelRef)
		s.call(Call{At: ev.At, Ref: claimModelRef, Request: SetModelRequest{Model: Value(model)}}, to)
	}
	if !o.MaxThinkingTokens.IsZero() {
		sp.Waits = append(sp.Waits, claimThinkingRef)
		s.call(Call{At: ev.At, Ref: claimThinkingRef, Request: SetMaxThinkingTokensRequest{MaxThinkingTokens: o.MaxThinkingTokens}}, to)
	}
}

func isClaimRef(ref string) bool { return strings.HasPrefix(ref, claimRefs) }

// claimAnswered takes the CLI's answer to one of a claim's requests. A refused claim_session rejects claimed at once,
// whatever else the CLI has not answered, and ends stdin with the prompt it held unwritten. A refused option waits for
// the other answers. After a refused overlay the SDK closes the query, and after a refused model or thinking budget
// the session runs on.
func (s *State) claimAnswered(ref string, res Resolve, to Effects) {
	sp := &s.d.Lifecycle.Spare
	if sp.Settled {
		return
	}
	s.touch()
	if refused, ok := res.Err.(*ControlError); ok && ref == claimSessionRef {
		reason, _, _ := strings.Cut(refused.Message, ":")
		sp.Holds, s.d.Held = nil, nil
		s.rejectClaim(&ClaimError{Reason: reason, Message: refused.Message, Refused: true}, to)
		s.closeInput(to)
		return
	}
	sp.Waits = slices.DeleteFunc(sp.Waits, func(r string) bool { return r == ref })
	if ref == claimSessionRef {
		sp.Result = claimedResult(res.Value)
		var answer struct {
			Initialize json.RawMessage `json:"initialize"`
		}
		if json.Unmarshal(res.Value, &answer) == nil && len(answer.Initialize) > 0 {
			s.d.Control.Answer = answer.Initialize
		}
	}
	if res.Err != nil {
		sp.refuseOption(ref, res.Err)
	}
	if res.Err == nil && slices.Contains(sp.Holds, ref) {
		sp.Holds = slices.DeleteFunc(sp.Holds, func(r string) bool { return r == ref })
		if !sp.holdsPrompt() {
			held := s.d.Held
			s.d.Held = nil
			for _, line := range held {
				s.write(to, line)
			}
			s.mayCloseInput(to)
		}
	}
	if len(sp.Waits) > 0 {
		return
	}
	s.settleClaim(to)
	if sp.holdsPrompt() {
		s.closeCalls(to)
		s.refuse(nil, false, nil, to)
	}
}

// refuseOption keeps the first refusal, but an overlay's over a model's or a thinking budget's.
func (sp *spareState) refuseOption(ref string, err error) {
	switch {
	case ref == claimSettingsRef:
		sp.Refusal = &ClaimError{Reason: "settings_not_applied", Message: err.Error()}
	case sp.Refusal == nil:
		sp.Refusal = &ClaimError{Reason: "option_not_applied", Message: err.Error()}
	}
}

func claimedResult(answer json.RawMessage) json.RawMessage {
	var a struct {
		Cwd           string       `json:"cwd"`
		SessionID     string       `json:"session_id"`
		ParkedMs      Opt[float64] `json:"parked_ms"`
		SdkMcpSettled bool         `json:"sdk_mcp_settled"`
	}
	_ = json.Unmarshal(answer, &a)
	b, _ := json.Marshal(Claimed{Cwd: a.Cwd, SessionID: a.SessionID, ParkedMs: a.ParkedMs, SdkMcpSettled: a.SdkMcpSettled})
	return b
}

// settleClaim settles a claim whose session the CLI bound.
func (s *State) settleClaim(to Effects) {
	sp := &s.d.Lifecycle.Spare
	if sp.Refusal != nil {
		sp.Refusal.Claim = sp.Result
		s.rejectClaim(sp.Refusal, to)
		return
	}
	sp.Settled = true
	s.touch()
	to.Resolve(Resolve{Ref: ClaimedRef, Value: sp.Result})
}

func (s *State) rejectClaim(err error, to Effects) {
	s.d.Lifecycle.Spare.Settled = true
	s.touch()
	to.Resolve(Resolve{Ref: ClaimedRef, Err: err})
}

// spareClosed rejects claimed with spare_closed when close() comes before a claim (lifecycle/spare-close-unclaimed).
func (s *State) spareClosed(to Effects) {
	sp := s.d.Lifecycle.Spare
	if sp.Parked && !sp.Claimed && !sp.Settled {
		s.rejectClaim(&ClaimError{Reason: "spare_closed"}, to)
	}
}

// spareEnded settles a claim the query's end left open: spare_exited before a claim
// (lifecycle/spare-killed-before-claim, spare-terminated-before-claim, spare-scalar-line-before-claim), and the error
// a waiting call would get while claim_session has no answer (lifecycle/spare-claim-open-at-exit,
// spare-claim-open-at-clean-exit, spare-claim-open-at-abort, spare-claim-open-at-close,
// spare-scalar-line-during-claim, spare-claim-settings-refused-at-exit). Once the CLI bound the session, an option
// without an answer counts as refused (lifecycle/spare-claim-model-open-at-exit).
func (s *State) spareEnded(err error, to Effects) {
	sp := &s.d.Lifecycle.Spare
	if !sp.Parked {
		return
	}
	s.d.Calls = slices.DeleteFunc(s.d.Calls, func(c pendingCall) bool { return isClaimRef(c.Ref) })
	switch {
	case sp.Settled:
	case !sp.Claimed:
		s.rejectClaim(&ClaimError{Reason: "spare_exited"}, to)
	case sp.Result == nil:
		s.rejectClaim(err, to)
	default:
		for _, ref := range sp.Waits {
			sp.refuseOption(ref, err)
		}
		s.settleClaim(to)
	}
}
