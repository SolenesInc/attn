package sessioncost

type Observation struct {
	ObservationID string `json:"observation_id"`
	Model         string `json:"model"`
	Purpose       string `json:"purpose,omitempty"`
	FastMode      bool   `json:"fast_mode,omitempty"`
	Usage         Usage  `json:"usage"`
	Final         bool   `json:"-"`
}

type Checkpoint struct {
	Initialized bool               `json:"initialized,omitempty"`
	Sources     map[string]*Source `json:"sources,omitempty"`
}

type Source struct {
	Root                  bool                   `json:"root,omitempty"`
	Initialized           bool                   `json:"initialized,omitempty"`
	Cursor                string                 `json:"cursor,omitempty"`
	UsageUnavailable      bool                   `json:"usage_unavailable,omitempty"`
	MeasurementIncomplete bool                   `json:"measurement_incomplete,omitempty"`
	Ledger                Ledger                 `json:"ledger,omitempty"`
	Observations          map[string]Observation `json:"observations,omitempty"`
	Finalized             []string               `json:"finalized,omitempty"`
}
