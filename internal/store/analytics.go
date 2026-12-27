package store

import (
	"database/sql"
)

func (s *Store) homeSettingLocked(key, home string) string {
	if home == "" {
		return s.home.getSettingLocked(key)
	}
	return s.mirror.settingLocked(key, home)
}

func clearAnalyticsOutbox(db interface {
	Exec(string, ...any) (sql.Result, error)
}) (int64, error) {
	result, err := db.Exec("DELETE FROM analytics_outbox")
	if err != nil {
		return 0, err
	}
	if _, err := db.Exec("DELETE FROM analytics_builds"); err != nil {
		return 0, err
	}
	return result.RowsAffected()
}
