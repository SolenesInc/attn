package diag

import (
	"github.com/victorarias/attn/internal/protocol"
)

type RoleMemory struct {
	Role           string                   `json:"role"`
	Shell          string                   `json:"shell,omitempty"`
	Count          int                      `json:"count"`
	ResidentBytes  uint64                   `json:"resident_bytes"`
	FootprintBytes uint64                   `json:"footprint_bytes,omitempty"`
	Split          *WebContentSplit         `json:"split,omitempty"`
	Performance    *protocol.AppPerformance `json:"performance,omitempty"`
}

type WebContentSplit struct {
	WebKitMallocBytes  uint64 `json:"webkit_malloc_bytes"`
	OwnedGraphicsBytes uint64 `json:"owned_graphics_bytes"`
	GigacageBytes      uint64 `json:"gigacage_bytes"`
}
