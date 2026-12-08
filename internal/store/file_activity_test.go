package store

import (
	"slices"
	"testing"
	"time"
)

func TestFileActivityCountsALateTouchAtItsOwnTimeAndKeepsLastAt(t *testing.T) {
	s := New()
	day := time.Now().Add(-24 * time.Hour).Truncate(time.Second)
	earlier := day.Add(-48 * time.Hour)
	for _, touch := range []struct {
		path string
		at   time.Time
	}{
		{"/alone.md", day},
		{"/late.md", day}, {"/late.md", earlier},
		{"/in-order.md", earlier}, {"/in-order.md", day},
		{"/twice.md", day}, {"/twice.md", day},
	} {
		s.RecordFileActivity(FileActivity{ProfileID: "p1", Host: s.MachineID(), Path: touch.path, Source: FileActivitySourceOpened, SessionID: "s1", At: touch.at})
	}
	files := s.GetRecentFiles("p1")
	var ranked []string
	for _, file := range files {
		ranked = append(ranked, file.Path)
		if file.Path == "/late.md" && (file.Count != 2 || file.LastAt != day.Local().Format(time.RFC3339)) {
			t.Fatalf("late.md = %+v, want two touches with the latest one's time %s", file, day.Local().Format(time.RFC3339))
		}
	}
	if want := []string{"/twice.md", "/in-order.md", "/late.md", "/alone.md"}; !slices.Equal(ranked, want) {
		t.Fatalf("ranked = %v, want %v: a touch reported late counts as much as the same touch reported in order, and less than a touch now", ranked, want)
	}
}
