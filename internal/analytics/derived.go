package analytics

type Launch string

type SessionTraits struct {
	Harness        string `json:"harness"`
	Model          string `json:"model,omitempty"`
	ModelRequested string `json:"model_requested,omitempty"`
	Launch         Launch `json:"launch"`
	State          string `json:"state,omitempty"`
}
