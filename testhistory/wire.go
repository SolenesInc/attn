package testhistory

import "time"

type HistoryState struct {
	MainHead       string    `json:"main_head"`
	MainCommits    int       `json:"main_commits"`
	NewestEvidence string    `json:"newest_evidence,omitempty"`
	BehindHead     int       `json:"behind_head"`
	Receipts       int       `json:"receipts"`
	WindowStart    time.Time `json:"window_start"`
}

type MainFailures struct {
	HistoryState
	Lanes []UnitLane `json:"lanes"`
}

type UnitHistory struct {
	HistoryState
	Unit  string         `json:"unit"`
	Lanes []LaneStanding `json:"lanes"`
	Costs []UnitCost     `json:"costs"`
}

type UnitCost struct {
	Lane    Lane   `json:"lane"`
	Machine string `json:"machine"`
	MS      int64  `json:"ms"`
	Samples int    `json:"samples"`
}
