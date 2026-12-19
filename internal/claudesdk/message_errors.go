package claudesdk

import "encoding/json"

func onAuthStatus(s *State, m Message, to Effects) { s.yield(m, to) }

func onRateLimitEvent(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemApiRetry(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemModelRefusalFallback(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemModelRefusalNoFallback(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemSessionWritesLost(s *State, m Message, to Effects) { s.yield(m, to) }

func onSystemModelFallback(s *State, m Message, to Effects) { s.yield(m, to) }

// AssistantMessageError is SDKAssistantMessageError: why the CLI ended a turn or retried a request, on an assistant
// message's error, on api_retry and on the StopFailure hook. The CLI may add values.
type AssistantMessageError string

const (
	AssistantErrorAuthenticationFailed AssistantMessageError = "authentication_failed"
	AssistantErrorOauthOrgNotAllowed   AssistantMessageError = "oauth_org_not_allowed"
	AssistantErrorAccountOnHold        AssistantMessageError = "account_on_hold"
	AssistantErrorVerificationRequired AssistantMessageError = "verification_required"
	AssistantErrorBillingError         AssistantMessageError = "billing_error"
	AssistantErrorRateLimit            AssistantMessageError = "rate_limit"
	AssistantErrorOverloaded           AssistantMessageError = "overloaded"
	AssistantErrorInvalidRequest       AssistantMessageError = "invalid_request"
	AssistantErrorModelNotFound        AssistantMessageError = "model_not_found"
	AssistantErrorServerError          AssistantMessageError = "server_error"
	AssistantErrorUnknown              AssistantMessageError = "unknown"
	AssistantErrorMaxOutputTokens      AssistantMessageError = "max_output_tokens"
	AssistantErrorCloudCredentialError AssistantMessageError = "cloud_credential_error"
)

// APIRetryMessage is SDKAPIRetryMessage, system/api_retry: a failed request the CLI retries after RetryDelayMs.
// ErrorStatus is null for a failure with no HTTP response.
type APIRetryMessage struct {
	Attempt      int                     `json:"attempt"`
	MaxRetries   int                     `json:"max_retries"`
	RetryDelayMs float64                 `json:"retry_delay_ms"`
	ErrorStatus  Null[int]               `json:"error_status"`
	Error        AssistantMessageError   `json:"error"`
	NoResponse   Opt[APIRetryNoResponse] `json:"no_response,omitzero"`
	UsageLimit   Opt[APIRetryUsageLimit] `json:"usage_limit,omitzero"`
	UUID         string                  `json:"uuid"`
	SessionID    string                  `json:"session_id"`
}

type APIRetryNoResponse struct {
	WaitedMs    float64 `json:"waited_ms"`
	RetryWaitMs float64 `json:"retry_wait_ms"`
}

// APIRetryUsageLimit is a retry that waits for the account's usage limit to reset at ResetsAt, in unix seconds.
type APIRetryUsageLimit struct {
	RateLimitType Opt[string] `json:"rate_limit_type,omitzero"`
	ResetsAt      float64     `json:"resets_at"`
}

// AuthStatusMessage is SDKAuthStatusMessage, auth_status: a sign-in in progress, or its failure in Error.
type AuthStatusMessage struct {
	IsAuthenticating bool        `json:"isAuthenticating"`
	Output           []string    `json:"output"`
	Error            Opt[string] `json:"error,omitzero"`
	UUID             string      `json:"uuid"`
	SessionID        string      `json:"session_id"`
}

// RateLimitEvent is SDKRateLimitEvent, rate_limit_event: the subscription's rate limit changed.
type RateLimitEvent struct {
	RateLimitInfo RateLimitInfo `json:"rate_limit_info"`
	UUID          string        `json:"uuid"`
	SessionID     string        `json:"session_id"`
}

// RateLimitInfo is SDKRateLimitInfo. Its string fields carry the CLI's values, which may grow.
type RateLimitInfo struct {
	Status                          string       `json:"status"`
	ResetsAt                        Opt[float64] `json:"resetsAt,omitzero"`
	RateLimitType                   Opt[string]  `json:"rateLimitType,omitzero"`
	Utilization                     Opt[float64] `json:"utilization,omitzero"`
	OverageStatus                   Opt[string]  `json:"overageStatus,omitzero"`
	OverageResetsAt                 Opt[float64] `json:"overageResetsAt,omitzero"`
	OverageDisabledReason           Opt[string]  `json:"overageDisabledReason,omitzero"`
	IsUsingOverage                  Opt[bool]    `json:"isUsingOverage,omitzero"`
	OverageInUse                    Opt[bool]    `json:"overageInUse,omitzero"`
	OverageEnabled                  Opt[bool]    `json:"overageEnabled,omitzero"`
	SurpassedThreshold              Opt[float64] `json:"surpassedThreshold,omitzero"`
	LimitScope                      Opt[string]  `json:"limitScope,omitzero"`
	ErrorCode                       Opt[string]  `json:"errorCode,omitzero"`
	CanUserPurchaseCredits          Opt[bool]    `json:"canUserPurchaseCredits,omitzero"`
	HasChargeableSavedPaymentMethod Opt[bool]    `json:"hasChargeableSavedPaymentMethod,omitzero"`
}

// ModelFallbackMessage is system/model_fallback, a kind sdk.d.ts does not declare: FallbackModel answers in place of
// OriginalModel for the reason Trigger names, model_not_found in errors/model-not-found-fallback and last_resort in
// hooks/stop-failure.
type ModelFallbackMessage struct {
	Trigger       string `json:"trigger"`
	OriginalModel string `json:"original_model"`
	FallbackModel string `json:"fallback_model"`
	Content       string `json:"content"`
	UUID          string `json:"uuid"`
	SessionID     string `json:"session_id"`
}

// ModelRefusalFallbackMessage is SDKModelRefusalFallbackMessage, system/model_refusal_fallback: a refused turn
// retried on FallbackModel. RetractedMessageUUIDs are messages the caller drops from its transcript.
type ModelRefusalFallbackMessage struct {
	Trigger                string        `json:"trigger"`
	Direction              string        `json:"direction"`
	Scope                  Opt[string]   `json:"scope,omitzero"`
	OriginalModel          string        `json:"original_model"`
	FallbackModel          string        `json:"fallback_model"`
	RequestID              Null[string]  `json:"request_id"`
	APIRefusalCategory     Null[string]  `json:"api_refusal_category,omitzero"`
	APIRefusalExplanation  Null[string]  `json:"api_refusal_explanation,omitzero"`
	RetractedMessageUUIDs  Opt[[]string] `json:"retracted_message_uuids,omitzero"`
	RefusedUserMessageUUID Null[string]  `json:"refused_user_message_uuid,omitzero"`
	Content                string        `json:"content"`
	UUID                   string        `json:"uuid"`
	SessionID              string        `json:"session_id"`
}

// ModelRefusalNoFallbackMessage is SDKModelRefusalNoFallbackMessage, system/model_refusal_no_fallback: a refused
// turn that no fallback retries.
type ModelRefusalNoFallbackMessage struct {
	OriginalModel          string       `json:"original_model"`
	RequestID              Null[string] `json:"request_id"`
	APIRefusalCategory     Null[string] `json:"api_refusal_category,omitzero"`
	APIRefusalExplanation  Null[string] `json:"api_refusal_explanation,omitzero"`
	RefusedUserMessageUUID Null[string] `json:"refused_user_message_uuid,omitzero"`
	Content                string       `json:"content"`
	UUID                   string       `json:"uuid"`
	SessionID              string       `json:"session_id"`
}

// SessionWritesLostMessage is SDKSessionWritesLostMessage, system/session_writes_lost: the CLI could not save what
// Lost names, for the reason ErrorCode names.
type SessionWritesLostMessage struct {
	ErrorCode            string        `json:"error_code"`
	Lost                 []string      `json:"lost"`
	TranscriptSessionIDs Opt[[]string] `json:"transcript_session_ids,omitzero"`
	UUID                 string        `json:"uuid"`
	SessionID            string        `json:"session_id"`
}

func (m Message) APIRetry() (APIRetryMessage, bool) {
	return errorsView[APIRetryMessage](m, "system/api_retry")
}

func (m Message) AuthStatus() (AuthStatusMessage, bool) {
	return errorsView[AuthStatusMessage](m, "auth_status")
}

func (m Message) RateLimitEvent() (RateLimitEvent, bool) {
	return errorsView[RateLimitEvent](m, "rate_limit_event")
}

func (m Message) ModelFallback() (ModelFallbackMessage, bool) {
	return errorsView[ModelFallbackMessage](m, "system/model_fallback")
}

func (m Message) ModelRefusalFallback() (ModelRefusalFallbackMessage, bool) {
	return errorsView[ModelRefusalFallbackMessage](m, "system/model_refusal_fallback")
}

func (m Message) ModelRefusalNoFallback() (ModelRefusalNoFallbackMessage, bool) {
	return errorsView[ModelRefusalNoFallbackMessage](m, "system/model_refusal_no_fallback")
}

func (m Message) SessionWritesLost() (SessionWritesLostMessage, bool) {
	return errorsView[SessionWritesLostMessage](m, "system/session_writes_lost")
}

// errorsView reads m as the view of its kind; false when m is another kind or its fields do not fit the view.
func errorsView[V any](m Message, kind string) (V, bool) {
	var v V
	if m.Kind() != kind {
		return v, false
	}
	if err := json.Unmarshal(m.Raw, &v); err != nil {
		return v, false
	}
	return v, true
}
