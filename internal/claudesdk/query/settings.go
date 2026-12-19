package query

import (
	"errors"

	"github.com/victorarias/attn/internal/claudesdk"
)

// ApplyFlagSettings merges settings into the CLI's flag settings layer.
func (q *Query) ApplyFlagSettings(settings claudesdk.Settings) error {
	_, err := q.Call("applyFlagSettings", settings)
	return settingsRefused(err)
}

// UpdateSettings writes settings into the settings file source names, through the CLI's own writer.
func (q *Query) UpdateSettings(source string, settings claudesdk.Settings) error {
	_, err := q.Call("updateSettings", source, settings)
	return settingsRefused(err)
}

// ReloadPlugins reloads plugins from disk, and adds options.AddPlugins, returning the CLI's refreshed components.
func (q *Query) ReloadPlugins(options claudesdk.ReloadPluginsOptions) (claudesdk.ReloadPluginsResponse, error) {
	answer, err := q.Call("reloadPlugins", options)
	return answer, settingsRefused(err)
}

// ReloadSkills reloads skills from disk and returns the CLI's refreshed skill list.
func (q *Query) ReloadSkills() (claudesdk.ReloadSkillsResponse, error) {
	answer, err := q.Call("reloadSkills")
	return answer, settingsRefused(err)
}

// ReloadOutputStyles re-reads the output style folders and returns the CLI's refreshed style names.
func (q *Query) ReloadOutputStyles() (claudesdk.ReloadOutputStylesResponse, error) {
	answer, err := q.Call("reloadOutputStyles")
	return answer, settingsRefused(err)
}

// settingsRefusal is the CLI's refusal of a settings method's request, as the SDK throws it.
type settingsRefusal struct{ *claudesdk.ControlError }

func (e *settingsRefusal) Unwrap() error { return e.ControlError }

func (e *settingsRefusal) Kind() claudesdk.ErrorKind {
	return claudesdk.ErrorKind{Name: "Error", Fields: claudesdk.Record[any]{{Key: "errorClass", Value: "control_request_failed"}}}
}

func settingsRefused(err error) error {
	var refused *claudesdk.ControlError
	if errors.As(err, &refused) {
		return &settingsRefusal{refused}
	}
	return err
}
