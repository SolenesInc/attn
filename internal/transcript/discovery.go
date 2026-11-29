package transcript

import (
	"bufio"
	"bytes"
	"encoding/json"
	"io/fs"
	"os"
	"path/filepath"
	"strings"

	"github.com/victorarias/attn/internal/toolhome"
)

func FindCodexTranscriptForResume(codexHome, resumeID string) string {
	resumeID = strings.TrimSpace(resumeID)
	if resumeID == "" || codexHome == "" {
		return ""
	}
	if path := findCodexTranscriptForResumeIn(filepath.Join(codexHome, "sessions"), resumeID, readFirstJSONLLine); path != "" {
		return path
	}
	return FindArchivedCodexTranscript(codexHome, resumeID)
}

func FindArchivedCodexTranscript(codexHome, resumeID string) string {
	resumeID = strings.TrimSpace(resumeID)
	if resumeID == "" || codexHome == "" {
		return ""
	}
	return findCodexTranscriptForResumeIn(filepath.Join(codexHome, "archived_sessions"), resumeID, readFirstJSONLLine)
}

func findCodexTranscriptForResumeIn(sessionsDir, resumeID string, readLine func(string) ([]byte, error)) string {
	var found string
	_ = filepath.WalkDir(sessionsDir, func(path string, d os.DirEntry, err error) error {
		if err != nil || d.IsDir() || !strings.HasSuffix(d.Name(), resumeID+".jsonl") {
			return nil
		}
		line, readErr := readLine(path)
		if readErr != nil && len(line) == 0 {
			return nil
		}
		var entry struct {
			Type    string `json:"type"`
			Payload struct {
				ID string `json:"id"`
			} `json:"payload"`
		}
		if json.Unmarshal(bytes.TrimSpace(line), &entry) == nil && entry.Type == "session_meta" && strings.TrimSpace(entry.Payload.ID) == resumeID {
			found = path
			return fs.SkipAll
		}
		return nil
	})
	return found
}

func readFirstJSONLLine(path string) ([]byte, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	return bufio.NewReader(f).ReadBytes('\n')
}

func FindClaudeTranscript(sessionID string) string {
	if strings.TrimSpace(sessionID) == "" {
		return ""
	}

	homeDir, err := toolhome.Dir()
	if err != nil {
		return ""
	}

	projectsDir := filepath.Join(homeDir, ".claude", "projects")
	transcriptName := sessionID + ".jsonl"
	var found string

	filepath.WalkDir(projectsDir, func(path string, d os.DirEntry, err error) error {
		if err != nil {
			return nil
		}
		if !d.IsDir() {
			return nil
		}
		if path == projectsDir {
			return nil
		}

		transcriptPath := filepath.Join(path, transcriptName)
		if _, statErr := os.Stat(transcriptPath); statErr == nil {
			found = transcriptPath
			return filepath.SkipAll
		}

		return filepath.SkipDir
	})

	return found
}
