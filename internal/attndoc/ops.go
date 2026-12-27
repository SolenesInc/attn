package attndoc

import (
	"encoding/json"
)

type OpKind string

const (
	OpInsert  OpKind = "insert"
	OpDelete  OpKind = "delete"
	OpSetAttr OpKind = "set_attr"
	OpSplice  OpKind = "splice"
)

type Op struct {
	Op             OpKind            `json:"op"`
	BlockID        string            `json:"block_id,omitempty"`
	ParentID       string            `json:"parent_id,omitempty"`
	Index          int               `json:"index,omitempty"`
	FromParentID   string            `json:"from_parent_id,omitempty"`
	FromIndex      *int              `json:"from_index,omitempty"`
	Block          *Block            `json:"block,omitempty"`
	Key            string            `json:"key,omitempty"`
	Value          json.RawMessage   `json:"value,omitempty"`
	At             int               `json:"at,omitempty"`
	Del            int               `json:"del,omitempty"`
	Ins            string            `json:"ins,omitempty"`
	Start          int               `json:"start,omitempty"`
	End            int               `json:"end,omitempty"`
	Mark           *Mark             `json:"mark,omitempty"`
	Mode           string            `json:"mode,omitempty"`
	NewID          string            `json:"new_id,omitempty"`
	NewType        string            `json:"new_type,omitempty"`
	TargetID       string            `json:"target_id,omitempty"`
	SourceID       string            `json:"source_id,omitempty"`
	TargetType     string            `json:"target_type,omitempty"`
	TargetLen      int               `json:"target_len,omitempty"`
	TargetMarkTags []string          `json:"target_mark_tags,omitempty"`
	TargetKidsLen  int               `json:"target_kids_len,omitempty"`
	Source         *Block            `json:"source,omitempty"`
	DeletedIDs     []string          `json:"deleted_ids,omitempty"`
	OldText        *string           `json:"old_text,omitempty"`
	OldTexts       map[string]string `json:"old_texts,omitempty"`
	SplitOff       []string          `json:"-"`
}
