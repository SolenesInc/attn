package streamjson

func (fx *effects) initModel(id string, effort *string) {
	want := fx.m.view.model
	if id == "" || fx.s.Switching != nil || want == nil || want.Harness != fx.m.h.def.ID() || want.Asked {
		return
	}
	now, changed := model{ID: want.ID, Effort: want.Effort}, false
	if id != want.ID && configOf(fx.st.Head.AgentConfig).Aliases[want.ID] != id {
		now.ID, changed = id, true
	}
	if effort != nil && *effort != "" && *effort != want.Effort {
		now.Effort, changed = *effort, true
	}
	if changed {
		fx.s.Model, fx.dirty = now, true
		fx.noteModel("")
	}
}
