package query

import (
	"errors"

	"github.com/victorarias/attn/internal/claudesdk"
)

func (q *Query) ApplyFlagSettings(settings claudesdk.Settings) error {
	_, err := q.Call("applyFlagSettings", settings)
	return settingsRefused(err)
}

func (q *Query) UpdateSettings(source string, settings claudesdk.Settings) error {
	_, err := q.Call("updateSettings", source, settings)
	return settingsRefused(err)
}

func (q *Query) ReloadPlugins(options claudesdk.ReloadPluginsOptions) (claudesdk.ReloadPluginsResponse, error) {
	answer, err := q.Call("reloadPlugins", options)
	return answer, settingsRefused(err)
}

func (q *Query) ReloadSkills() (claudesdk.ReloadSkillsResponse, error) {
	answer, err := q.Call("reloadSkills")
	return answer, settingsRefused(err)
}

func (q *Query) ReloadOutputStyles() (claudesdk.ReloadOutputStylesResponse, error) {
	answer, err := q.Call("reloadOutputStyles")
	return answer, settingsRefused(err)
}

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
