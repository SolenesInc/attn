package daemon

import (
	"bytes"
	"encoding/json"
	"fmt"
	"math"
	"slices"
	"strconv"
	"strings"

	"github.com/victorarias/attn/internal/setting"
)

var (
	desktopAudioPacks    = []string{"subtle", "crisp", "system"}
	desktopAudioChannels = []string{"approval", "error", "ask", "turn_owed", "delegate_done"}
	desktopAudioGates    = []string{"off", "blurred", "focused", "always"}
)

type desktopAudioChannelOverride struct {
	When   *string  `json:"when"`
	Sound  *string  `json:"sound"`
	Volume *float64 `json:"volume"`
}

func validateDesktopAudioVolume(value string) error {
	v, err := strconv.ParseFloat(strings.TrimSpace(value), 64)
	if err != nil || math.IsNaN(v) || math.IsInf(v, 0) {
		return fmt.Errorf("%s must be a number between 0.0 and 1.0, got %q", setting.DesktopAudioVolume.Key, value)
	}
	if v < 0.0 || v > 1.0 {
		return fmt.Errorf("%s must be between 0.0 and 1.0, got %q", setting.DesktopAudioVolume.Key, value)
	}
	return nil
}

func validateDesktopAudioPack(value string) error {
	return validateChoice("desktop audio pack", value, desktopAudioPacks...)
}

func validateDesktopAudioChannels(value string) error {
	trimmed := strings.TrimSpace(value)
	if trimmed == "" {
		return nil
	}
	var raw map[string]json.RawMessage
	decoder := json.NewDecoder(strings.NewReader(trimmed))
	if err := decoder.Decode(&raw); err != nil {
		return fmt.Errorf("%s must be a JSON object: %v", setting.DesktopAudioChannels.Key, err)
	}
	if err := ensureJSONEOF(decoder); err != nil {
		return fmt.Errorf("%s must be a single JSON object: %v", setting.DesktopAudioChannels.Key, err)
	}
	if raw == nil {
		return fmt.Errorf("%s must be a JSON object, not null", setting.DesktopAudioChannels.Key)
	}
	for channel, entry := range raw {
		if !slices.Contains(desktopAudioChannels, channel) {
			return fmt.Errorf("%s: unknown channel %q (must be one of %s)", setting.DesktopAudioChannels.Key, channel, strings.Join(desktopAudioChannels, ", "))
		}
		entryTrimmed := bytes.TrimSpace(entry)
		if len(entryTrimmed) == 0 || entryTrimmed[0] != '{' {
			return fmt.Errorf("%s: channel %q must be a JSON object", setting.DesktopAudioChannels.Key, channel)
		}
		var cfg desktopAudioChannelOverride
		entryDecoder := json.NewDecoder(bytes.NewReader(entryTrimmed))
		entryDecoder.DisallowUnknownFields()
		if err := entryDecoder.Decode(&cfg); err != nil {
			return fmt.Errorf("%s: channel %q: %v", setting.DesktopAudioChannels.Key, channel, err)
		}
		if err := ensureJSONEOF(entryDecoder); err != nil {
			return fmt.Errorf("%s: channel %q: %v", setting.DesktopAudioChannels.Key, channel, err)
		}
		if cfg.When != nil && !slices.Contains(desktopAudioGates, *cfg.When) {
			return fmt.Errorf("%s: channel %q when must be one of %s, got %q", setting.DesktopAudioChannels.Key, channel, strings.Join(desktopAudioGates, ", "), *cfg.When)
		}
		if cfg.Sound != nil && strings.ContainsRune(*cfg.Sound, '\x00') {
			return fmt.Errorf("%s: channel %q sound must not contain NUL bytes", setting.DesktopAudioChannels.Key, channel)
		}
		if cfg.Volume != nil {
			v := *cfg.Volume
			if math.IsNaN(v) || math.IsInf(v, 0) || v < 0.0 || v > 1.0 {
				return fmt.Errorf("%s: channel %q volume must be between 0.0 and 1.0", setting.DesktopAudioChannels.Key, channel)
			}
		}
	}
	return nil
}
