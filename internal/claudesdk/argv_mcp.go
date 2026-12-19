package claudesdk

import "encoding/json"

type McpServerConfig = json.RawMessage

func argvMcpConfig(o *Options) []string { return nil }

func argvStrictMcpConfig(o *Options) []string { return nil }

func argvAwaitInitialize(o *Options) []string { return nil }

func refuseMcp(o *Options) error { return nil }
