package query

import (
	"github.com/victorarias/attn/internal/claudesdk"
)

func (q *Query) ApplyFlagSettings(settings claudesdk.Settings) error {
	_, err := q.Call("applyFlagSettings", settings)
	return err
}

func (q *Query) UpdateSettings(source string, settings claudesdk.Settings) error {
	_, err := q.Call("updateSettings", source, settings)
	return err
}

func (q *Query) ReloadPlugins(options claudesdk.ReloadPluginsOptions) (claudesdk.ReloadPluginsResponse, error) {
	return q.Call("reloadPlugins", options)
}

func (q *Query) ReloadSkills() (claudesdk.ReloadSkillsResponse, error) {
	return q.Call("reloadSkills")
}

func (q *Query) ReloadOutputStyles() (claudesdk.ReloadOutputStylesResponse, error) {
	return q.Call("reloadOutputStyles")
}
