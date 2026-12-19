package claudesdk

import "encoding/json"

type AgentDefinition = json.RawMessage

func initAgents(o *Options) (any, bool) { return nil, false }

func initPlugins(o *Options) (any, bool) { return nil, false }

func initSettings(o *Options) (any, bool) { return nil, false }

func initSkills(o *Options) (any, bool) { return nil, false }
