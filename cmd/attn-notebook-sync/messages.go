package main

const protocolVersion = 1

type request struct {
	Open       *openRequest       `json:"open,omitempty"`
	SetFolders *setFoldersRequest `json:"set_folders,omitempty"`
	Serve      *serveRequest      `json:"serve,omitempty"`
	Stop       *struct{}          `json:"stop,omitempty"`
}

type openRequest struct {
	Protocol      int     `json:"protocol"`
	Index         string  `json:"index"`
	Device        string  `json:"device"`
	Trash         string  `json:"trash"`
	TrashDays     int     `json:"trash_days"`
	ReportEveryMS int     `json:"report_every_ms"`
	WatchDelayS   float64 `json:"watch_delay_s"`
	shared
}

type setFoldersRequest struct {
	Request uint64 `json:"request"`
	shared
}

type shared struct {
	Peers   []string `json:"peers"`
	Folders []folder `json:"folders"`
}

type folder struct {
	ID     string `json:"id"`
	Root   string `json:"root"`
	Paused bool   `json:"paused"`
}

type serveRequest struct {
	Stream uint64 `json:"stream"`
	Peer   string `json:"peer"`
}

type answer struct {
	Opened    *struct{}         `json:"opened,omitempty"`
	Failed    *failedAnswer     `json:"failed,omitempty"`
	Done      *doneAnswer       `json:"done,omitempty"`
	Ended     *endedAnswer      `json:"ended,omitempty"`
	Status    *[]folderStatus   `json:"status,omitempty"`
	Conflicts *conflictsChanged `json:"conflicts,omitempty"`
	Missed    *struct{}         `json:"missed,omitempty"`
}

type failedAnswer struct {
	Error string `json:"error"`
}

type doneAnswer struct {
	Request uint64 `json:"request"`
	Error   string `json:"error"`
}

type endedAnswer struct {
	Stream uint64 `json:"stream"`
	Error  string `json:"error"`
}

type folderStatus struct {
	Folder        string `json:"folder"`
	Peer          string `json:"peer"`
	ScanComplete  bool   `json:"scan_complete"`
	LocalSequence int64  `json:"local_sequence"`
	PeerSequence  int64  `json:"peer_sequence"`
	NeedItems     int    `json:"need_items"`
	NeedDeletes   int    `json:"need_deletes"`
	NeedBytes     int64  `json:"need_bytes"`
	Error         string `json:"error"`
}

type conflictsChanged struct {
	Folder string   `json:"folder"`
	Paths  []string `json:"paths"`
}
