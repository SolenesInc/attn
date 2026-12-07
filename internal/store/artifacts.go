package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"time"
)

// ArtifactOwner is the seed the publishing session tends, or that session when it tends none.
type ArtifactOwner struct {
	SeedID    string
	SessionID string
}

type Artifact struct {
	ID          string
	ProfileID   string
	Owner       ArtifactOwner
	Name        string
	CreatedAt   time.Time
	WithdrawnAt time.Time
	Versions    []ArtifactVersion
}

func (a Artifact) Latest() ArtifactVersion { return a.Versions[len(a.Versions)-1] }

func (a Artifact) Version(n int) (ArtifactVersion, bool) {
	if n < 1 || n > len(a.Versions) {
		return ArtifactVersion{}, false
	}
	return a.Versions[n-1], true
}

type ArtifactVersion struct {
	Version     int
	SHA256      string
	Bytes       int
	States      []string
	Width       int
	PublishedBy string
	PublishedAt time.Time
}

// ArtifactPublish is one publish: States nil and Width 0 keep the latest version's.
type ArtifactPublish struct {
	NewID     string
	ProfileID string
	Owner     ArtifactOwner
	Name      string
	SHA256    string
	Bytes     int
	States    []string
	Width     int
	By        string
	At        time.Time
}

var ErrArtifactNotFound = errors.New("no such artifact")

func nullText(s string) any {
	if s == "" {
		return nil
	}
	return s
}

const artifactColumns = "id, profile_id, ifnull(owner_seed_id, ''), ifnull(owner_session_id, ''), name, created_at_ms, ifnull(withdrawn_at_ms, 0)"

func scanArtifact(row rowScanner) (Artifact, error) {
	var a Artifact
	var created, withdrawn int64
	if err := row.Scan(&a.ID, &a.ProfileID, &a.Owner.SeedID, &a.Owner.SessionID, &a.Name, &created, &withdrawn); err != nil {
		return Artifact{}, err
	}
	a.CreatedAt = time.UnixMilli(created).UTC()
	if withdrawn != 0 {
		a.WithdrawnAt = time.UnixMilli(withdrawn).UTC()
	}
	return a, nil
}

type querier interface {
	Query(string, ...any) (*sql.Rows, error)
	QueryRow(string, ...any) *sql.Row
}

func artifactVersions(q querier, id string) ([]ArtifactVersion, error) {
	rows, err := q.Query("SELECT version, sha256, bytes, states, width, published_by, published_at_ms FROM artifact_versions WHERE artifact_id = ? ORDER BY version", id)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []ArtifactVersion
	for rows.Next() {
		var v ArtifactVersion
		var states string
		var at int64
		if err := rows.Scan(&v.Version, &v.SHA256, &v.Bytes, &states, &v.Width, &v.PublishedBy, &at); err != nil {
			return nil, err
		}
		if err := json.Unmarshal([]byte(states), &v.States); err != nil {
			return nil, err
		}
		v.PublishedAt = time.UnixMilli(at).UTC()
		out = append(out, v)
	}
	return out, rows.Err()
}

func loadArtifact(q querier, where string, args ...any) (Artifact, error) {
	a, err := scanArtifact(q.QueryRow("SELECT "+artifactColumns+" FROM artifacts WHERE "+where, args...))
	if errors.Is(err, sql.ErrNoRows) {
		return Artifact{}, ErrArtifactNotFound
	}
	if err != nil {
		return Artifact{}, err
	}
	a.Versions, err = artifactVersions(q, a.ID)
	return a, err
}

const liveArtifactByName = "profile_id = ? AND ifnull(owner_seed_id, '') = ? AND ifnull(owner_session_id, '') = ? AND name = ? AND withdrawn_at_ms IS NULL"

// Artifact returns the artifact with id, withdrawn or not.
func (s *Store) Artifact(id string) (Artifact, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return Artifact{}, sql.ErrConnDone
	}
	return loadArtifact(s.db, "id = ?", id)
}

// LiveArtifact returns the owner's artifact named name that is not withdrawn.
func (s *Store) LiveArtifact(profileID string, owner ArtifactOwner, name string) (Artifact, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return Artifact{}, sql.ErrConnDone
	}
	return loadArtifact(s.db, liveArtifactByName, profileID, owner.SeedID, owner.SessionID, name)
}

// LiveArtifacts lists the profile's artifacts that are not withdrawn, by name.
func (s *Store) LiveArtifacts(profileID string) ([]Artifact, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.db == nil {
		return nil, sql.ErrConnDone
	}
	rows, err := s.db.Query("SELECT "+artifactColumns+" FROM artifacts WHERE profile_id = ? AND withdrawn_at_ms IS NULL ORDER BY name, id", profileID)
	if err != nil {
		return nil, err
	}
	var out []Artifact
	for rows.Next() {
		a, err := scanArtifact(rows)
		if err != nil {
			rows.Close()
			return nil, err
		}
		out = append(out, a)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}
	for i := range out {
		if out[i].Versions, err = artifactVersions(s.db, out[i].ID); err != nil {
			return nil, err
		}
	}
	return out, nil
}

// PublishArtifact adds a version to the owner's live artifact named p.Name, creating the artifact with p.NewID when
// there is none. The same bytes as the latest version add nothing and report unchanged. keep writes the version's
// bytes under the artifact's id before the version is committed; fact names the change committed with it.
func (s *Store) PublishArtifact(p ArtifactPublish, keep func(id string) error, fact func(Artifact) BusEvent) (Artifact, bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return Artifact{}, false, sql.ErrConnDone
	}
	tx, err := s.db.Begin()
	if err != nil {
		return Artifact{}, false, err
	}
	defer tx.Rollback()
	a, err := loadArtifact(tx, liveArtifactByName, p.ProfileID, p.Owner.SeedID, p.Owner.SessionID, p.Name)
	switch {
	case errors.Is(err, ErrArtifactNotFound):
		a = Artifact{ID: p.NewID, ProfileID: p.ProfileID, Owner: p.Owner, Name: p.Name, CreatedAt: p.At}
		if _, err := tx.Exec("INSERT INTO artifacts (id, profile_id, owner_seed_id, owner_session_id, name, created_at_ms) VALUES (?, ?, ?, ?, ?, ?)",
			a.ID, a.ProfileID, nullText(p.Owner.SeedID), nullText(p.Owner.SessionID), a.Name, p.At.UnixMilli()); err != nil {
			return Artifact{}, false, err
		}
	case err != nil:
		return Artifact{}, false, err
	case a.Latest().SHA256 == p.SHA256:
		return a, true, nil
	}
	next := ArtifactVersion{Version: len(a.Versions) + 1, SHA256: p.SHA256, Bytes: p.Bytes, States: p.States, Width: p.Width, PublishedBy: p.By, PublishedAt: p.At}
	if len(a.Versions) > 0 {
		latest := a.Latest()
		if next.States == nil {
			next.States = latest.States
		}
		if next.Width == 0 {
			next.Width = latest.Width
		}
	}
	if next.States == nil {
		next.States = []string{}
	}
	states, err := json.Marshal(next.States)
	if err != nil {
		return Artifact{}, false, err
	}
	if err := keep(a.ID); err != nil {
		return Artifact{}, false, err
	}
	if _, err := tx.Exec("INSERT INTO artifact_versions (artifact_id, version, sha256, bytes, states, width, published_by, published_at_ms) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
		a.ID, next.Version, next.SHA256, next.Bytes, string(states), next.Width, next.PublishedBy, p.At.UnixMilli()); err != nil {
		return Artifact{}, false, err
	}
	a.Versions = append(a.Versions, next)
	if _, err := appendBusEventsWith(tx, []BusEvent{fact(a)}, p.At); err != nil {
		return Artifact{}, false, err
	}
	return a, false, tx.Commit()
}

// WithdrawArtifact marks the artifact withdrawn; its versions stay listed so the caller can remove their bytes.
func (s *Store) WithdrawArtifact(id string, at time.Time, fact func(Artifact) BusEvent) (Artifact, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.db == nil {
		return Artifact{}, sql.ErrConnDone
	}
	tx, err := s.db.Begin()
	if err != nil {
		return Artifact{}, err
	}
	defer tx.Rollback()
	a, err := loadArtifact(tx, "id = ? AND withdrawn_at_ms IS NULL", id)
	if err != nil {
		return Artifact{}, err
	}
	if _, err := tx.Exec("UPDATE artifacts SET withdrawn_at_ms = ? WHERE id = ?", at.UnixMilli(), id); err != nil {
		return Artifact{}, err
	}
	a.WithdrawnAt = at
	if _, err := appendBusEventsWith(tx, []BusEvent{fact(a)}, at); err != nil {
		return Artifact{}, err
	}
	return a, tx.Commit()
}
