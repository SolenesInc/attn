package bridge

import (
	"fmt"
)

type Identity struct {
	DaemonID          string `json:"daemon_id"`
	Name              string `json:"name"`
	Instance          string `json:"instance"`
	Build             Build  `json:"build"`
	Home              string `json:"home,omitempty"`
	HomeID            string `json:"home_id,omitempty"`
	ProjectsDirectory string `json:"projects_directory,omitempty"`
	// MachineID is the sender's machine as its home knows it; PeerMachineID is the id the sender's home knows the
	// peer's machine by.
	MachineID     string `json:"machine_id,omitempty"`
	PeerMachineID string `json:"peer_machine_id,omitempty"`
	// Move is the sender's side of a move of the home that its peer may need to finish or undo.
	Move *MoveState `json:"move,omitempty"`
}

type MoveState struct {
	ID   string `json:"id"`
	Step string `json:"step"`
}

type Build struct {
	Version           string `json:"version"`
	SourceFingerprint string `json:"source_fingerprint"`
	ProtocolVersion   string `json:"protocol_version"`
}

func (b Build) String() string {
	return fmt.Sprintf("%s (source %s, protocol %s)", b.Version, b.SourceFingerprint, b.ProtocolVersion)
}

type Refusal struct {
	Peer      *Identity `json:"-"`
	Reason    string    `json:"reason"`
	Detail    string    `json:"detail"`
	Err       error     `json:"-"`
	AfterSend func()    `json:"-"`
}

func (r *Refusal) Error() string { return r.Detail }

func (r *Refusal) Unwrap() error { return r.Err }

type hello struct {
	Bridge int `json:"bridge"`
	Identity
	HostKey string   `json:"host_key,omitempty"`
	Refused *Refusal `json:"refused,omitempty"`
}

func greeting(self Identity) hello { return hello{Bridge: 2, Identity: self} }

func (h hello) check() error {
	if h.Bridge != 2 {
		return fmt.Errorf("bridge version 2 required, received %d; choose Update in Settings → Machines at the home", h.Bridge)
	}
	if h.DaemonID == "" {
		return fmt.Errorf("invalid bridge hello: bridge=%d, daemon_id=%q", h.Bridge, h.DaemonID)
	}
	return nil
}

func instanceRefusal(home, outpost Identity) *Refusal {
	if outpost.Instance == "" {
		return &Refusal{Peer: &outpost, Reason: "instance", Detail: fmt.Sprintf("outpost %s did not name its instance; choose Update in Settings → Machines at the home before connecting home instance %q", outpost.DaemonID, home.Instance)}
	}
	if home.Instance == "" || home.Instance != outpost.Instance {
		return &Refusal{Peer: &outpost, Reason: "instance", Detail: fmt.Sprintf("home instance %q cannot use outpost instance %q", home.Instance, outpost.Instance)}
	}
	return nil
}

func buildRefusal(self, peer Identity) *Refusal {
	if self.Build == peer.Build {
		return nil
	}
	return &Refusal{Reason: "build", Detail: fmt.Sprintf("daemon %s runs build %s; daemon %s runs build %s", self.DaemonID, self.Build, peer.DaemonID, peer.Build)}
}
