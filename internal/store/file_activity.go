package store

import (
	"database/sql"
	"encoding/json"
	"errors"
	"log"
	"math"
	"sort"
	"time"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
)

const FileActivitySourceOpened = "opened"

const FileActivitySourceEdited = "edited"

const (
	editedWeight  = 0.6
	useHalfLife   = 48 * time.Hour
	freshHalfLife = 30 * time.Minute
	freshBoost    = 5.0
)

func sourceWeight(source string) float64 {
	if source == FileActivitySourceEdited {
		return editedWeight
	}
	return 1
}

type HostPath struct {
	Host string
	Path string
}

type FileActivity struct {
	ProfileID string
	Host      string
	Path      string
	Source    string
	SessionID protocol.SessionID
	At        time.Time
}

func (s *Store) RecordFileActivity(activity FileActivity) {
	s.recordFileActivity(activity, false)
}

func (s *Store) CatchUpFileActivity(activity FileActivity) {
	s.recordFileActivity(activity, true)
}

func (s *Store) recordFileActivity(activity FileActivity, onlyNewer bool) {
	if activity.ProfileID == "" || activity.Path == "" || activity.Source == "" {
		return
	}

	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return
	}

	at := activity.At.Truncate(time.Second)
	var session any
	if activity.SessionID != "" {
		session = activity.SessionID
	}
	use := 1.0
	var stored float64
	var storedAt string
	err := s.home.db.QueryRow("SELECT use_score, last_at FROM file_activity WHERE profile_id = ? AND host = ? AND path = ? AND source = ?",
		activity.ProfileID, activity.Host, activity.Path, activity.Source).Scan(&stored, &storedAt)
	switch {
	case errors.Is(err, sql.ErrNoRows):
	case err != nil:
		log.Printf("[store] read file activity: %v", err)
		return
	default:
		last, err := time.Parse(time.RFC3339, storedAt)
		if err != nil {
			last = at
		}
		if onlyNewer && !at.After(last) {
			return
		}
		if at.Before(last) {
			use = stored + halved(last.Sub(at), useHalfLife)
			at, session = last, nil
		} else {
			use = stored*halved(at.Sub(last), useHalfLife) + 1
		}
	}
	s.execLog(`
		INSERT INTO file_activity (profile_id, host, path, source, session_id, last_at, count, use_score)
		VALUES (?, ?, ?, ?, ?, ?, 1, ?)
		ON CONFLICT(profile_id, host, path, source) DO UPDATE SET
			session_id = COALESCE(excluded.session_id, session_id),
			last_at = excluded.last_at,
			count = count + 1,
			use_score = excluded.use_score`,
		activity.ProfileID, activity.Host, activity.Path, activity.Source, session, at.Local().Format(time.RFC3339), use)
}

func halved(age, halfLife time.Duration) float64 {
	return math.Exp2(-max(age, 0).Seconds() / halfLife.Seconds())
}

func (s *Store) GetRecentFiles(profileID string) []protocol.FileActivity {
	if profileID == "" {
		return nil
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.home.db == nil {
		return nil
	}

	rows, err := s.home.db.Query(`SELECT host, path, source, session_id, last_at, count, use_score FROM file_activity WHERE profile_id = ?`, profileID)
	if err != nil {
		return nil
	}
	defer rows.Close()

	now := stepclock.Process().Wall()
	type ranked struct {
		file   protocol.FileActivity
		use    float64
		latest time.Time
		score  float64
	}
	merged := map[HostPath]*ranked{}
	var order []HostPath

	for rows.Next() {
		var entry protocol.FileActivity
		var session *protocol.SessionID
		var key HostPath
		var use float64
		if err := rows.Scan(&key.Host, &entry.Path, &entry.Source, &session, &entry.LastAt, &entry.Count, &use); err != nil {
			continue
		}
		key.Path = entry.Path
		entry.SessionID = session
		entry.Host = s.WireHost(key.Host)
		at, err := time.Parse(time.RFC3339, entry.LastAt)
		decayed := 0.0
		if err == nil {
			decayed = sourceWeight(entry.Source) * use * halved(now.Sub(at), useHalfLife)
		}

		existing, ok := merged[key]
		if !ok {
			merged[key] = &ranked{file: entry, use: decayed, latest: at}
			order = append(order, key)
			continue
		}
		existing.use += decayed
		existing.file.Count += entry.Count
		sameSecondOpen := at.Equal(existing.latest) && entry.Source == FileActivitySourceOpened
		if at.After(existing.latest) || sameSecondOpen {
			existing.latest = at
			existing.file.LastAt = entry.LastAt
			existing.file.Source = entry.Source
			existing.file.SessionID = entry.SessionID
		}
	}

	for _, r := range merged {
		r.score = math.Log1p(r.use)
		if !r.latest.IsZero() {
			r.score += freshBoost * halved(now.Sub(r.latest), freshHalfLife)
		}
	}
	sort.SliceStable(order, func(i, j int) bool {
		ki, kj := order[i], order[j]
		ri, rj := merged[ki], merged[kj]
		if ri.score != rj.score {
			return ri.score > rj.score
		}
		if !ri.latest.Equal(rj.latest) {
			return ri.latest.After(rj.latest)
		}
		if ki.Path != kj.Path {
			return ki.Path < kj.Path
		}
		return ki.Host < kj.Host
	})

	best := make([]protocol.FileActivity, 0, len(order))
	for _, key := range order {
		best = append(best, merged[key].file)
	}
	return best
}

func (s *Store) DeleteFileActivity(profileID, host string, paths ...string) {
	if profileID == "" || len(paths) == 0 {
		return
	}
	encodedPaths, _ := json.Marshal(paths)
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.home.db == nil {
		return
	}
	s.execLog("DELETE FROM file_activity WHERE profile_id = ? AND host = ? AND path IN (SELECT value FROM json_each(?))", profileID, host, string(encodedPaths))
}
