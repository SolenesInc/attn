package enrollment

import (
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

const (
	DaemonIDFileName = "daemon-id"
	RecordFileName   = "enrollment.json"
)

var ErrNoRecord = errors.New("no enrollment record")

var ErrNoDaemonID = errors.New("no daemon id")

type Role string

const (
	RoleHome    Role = "home"
	RoleOutpost Role = "outpost"
)

type Record struct {
	Role          Role   `json:"role,omitempty"`
	HomeID        string `json:"home_id,omitempty"`
	HomeName      string `json:"home_name,omitempty"`
	HomeDaemonID  string `json:"home_daemon_id"`
	MachineID     string `json:"machine_id,omitempty"`
	HomeMachineID string `json:"home_machine_id,omitempty"`
	Dial          string `json:"dial,omitempty"`
	OwnHomeID     string `json:"own_home_id,omitempty"`
	RecordedAt    string `json:"recorded_at,omitempty"`
}

type Status struct {
	DaemonID      string `json:"daemon_id"`
	Role          Role   `json:"role"`
	HomeID        string `json:"home_id,omitempty"`
	HomeName      string `json:"home_name,omitempty"`
	HomeDaemonID  string `json:"home_daemon_id,omitempty"`
	MachineID     string `json:"machine_id,omitempty"`
	HomeMachineID string `json:"home_machine_id,omitempty"`
	Dial          string `json:"dial,omitempty"`
}

func (s *Status) UnmarshalJSON(data []byte) error {
	type plain Status
	if err := json.Unmarshal(data, (*plain)(s)); err != nil {
		return err
	}
	switch {
	case s.Role == "" && s.HomeDaemonID != "":
		s.Role = RoleOutpost
		if s.HomeDaemonID == s.DaemonID {
			s.Role, s.HomeDaemonID = RoleHome, ""
		}
	case s.HomeID != "":
		s.HomeDaemonID = ""
	}
	return nil
}

func (s Status) IsHome() bool { return s.Role == RoleHome }

func (s Status) IsOutpost() bool { return s.Role == RoleOutpost }

func ReadDaemonID(dataRoot string) (string, error) {
	id, err := readDaemonIDFile(filepath.Join(dataRoot, DaemonIDFileName))
	if err != nil {
		return "", err
	}
	return id, nil
}

func (r Record) status(daemonID string) Status {
	return Status{DaemonID: daemonID, Role: r.Role, HomeID: r.HomeID, HomeName: r.HomeName, HomeDaemonID: r.HomeDaemonID, MachineID: r.MachineID, HomeMachineID: r.HomeMachineID, Dial: r.Dial}
}

func Load(dataRoot string) (Status, error) {
	daemonID, err := ReadDaemonID(dataRoot)
	if err != nil && !errors.Is(err, ErrNoDaemonID) {
		return Status{}, err
	}
	record, err := readRecord(filepath.Join(dataRoot, RecordFileName), daemonID)
	if err != nil {
		return Status{DaemonID: daemonID}, err
	}
	return record.status(daemonID), nil
}

func ValidDaemonID(id string) bool { return validID(id, "d-") }

func ValidHomeID(id string) bool { return validID(id, "h-") }

func validID(id, prefix string) bool {
	if !strings.HasPrefix(id, prefix) || len(id) != 34 {
		return false
	}
	_, err := hex.DecodeString(id[2:])
	return err == nil
}

func readDaemonIDFile(path string) (string, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return "", ErrNoDaemonID
		}
		return "", fmt.Errorf("read daemon id: %w", err)
	}
	id := strings.TrimSpace(string(data))
	if !ValidDaemonID(id) {
		return "", ErrNoDaemonID
	}
	return id, nil
}

func readRecord(path, daemonID string) (Record, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return Record{}, ErrNoRecord
		}
		return Record{}, fmt.Errorf("read enrollment record: %w", err)
	}
	var record Record
	if err := json.Unmarshal(data, &record); err != nil {
		return Record{}, fmt.Errorf("parse enrollment record %s: %w", path, err)
	}
	if record.HomeDaemonID != "" && !ValidDaemonID(record.HomeDaemonID) {
		return Record{}, fmt.Errorf("enrollment record %s names an invalid home daemon id %q", path, record.HomeDaemonID)
	}
	switch record.Role {
	case "":
		if record.HomeDaemonID == "" || record.HomeID != "" {
			return Record{}, fmt.Errorf("enrollment record %s has no role", path)
		}
		record.Role = RoleOutpost
		if record.HomeDaemonID == daemonID {
			record.Role, record.HomeDaemonID, record.HomeName = RoleHome, "", ""
		}
		return record, nil
	case RoleHome:
		if record.HomeID != "" && !ValidHomeID(record.HomeID) {
			return Record{}, fmt.Errorf("enrollment record %s names an invalid home id %q", path, record.HomeID)
		}
		return record, nil
	case RoleOutpost:
		if !ValidHomeID(record.HomeID) {
			return Record{}, fmt.Errorf("enrollment record %s names an invalid home id %q", path, record.HomeID)
		}
		return record, nil
	default:
		return Record{}, fmt.Errorf("enrollment record %s has unknown role %q", path, record.Role)
	}
}
