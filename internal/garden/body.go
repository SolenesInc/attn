package garden

import (
	"bytes"
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/victorarias/attn/internal/attndoc"
	"github.com/victorarias/attn/internal/docstore"
	"github.com/victorarias/attn/internal/protocol"
)

const CollectionBodyVersions = "body-versions"

type BodyVersion struct {
	Seed    string          `json:"seed"`
	Version int             `json:"version"`
	Body    string          `json:"body"`
	Doc     json.RawMessage `json:"doc,omitempty"`
}

func (v BodyVersion) ID() string { return fmt.Sprintf("%s-v%d", v.Seed, v.Version) }

func (v BodyVersion) Encode() ([]byte, error) { return json.Marshal(v) }

func DecodeBodyVersion(body []byte) (BodyVersion, error) {
	var version BodyVersion
	err := json.Unmarshal(body, &version)
	if err != nil {
		return BodyVersion{}, err
	}
	if len(version.Doc) > 0 && string(version.Doc) != "null" {
		parsed := attndoc.ParseTolerant(version.Doc)
		if !parsed.RawFallback {
			if canonical, mErr := attndoc.MarshalCanonical(parsed.Doc); mErr == nil {
				version.Doc = json.RawMessage(canonical)
			}
		}
	} else {
		version.Doc = nil
	}
	return version, nil
}

func SameSeedBody(sb SeedBody, version BodyVersion) bool {
	hasVersionDoc := len(version.Doc) > 0 && string(version.Doc) != "null"
	if sb.HasDoc() != hasVersionDoc {
		return false
	}
	if sb.HasDoc() {
		return bytes.Equal(sb.DocJSON, version.Doc)
	}
	return sb.Body == version.Body
}

func BodyVersionsSchema() docstore.CollectionSchema {
	return docstore.CollectionSchema{
		Namespace: Namespace, Collection: CollectionBodyVersions,
		Fields: []docstore.FieldSpec{
			{Name: "seed", Type: docstore.FieldString},
			{Name: "version", Type: docstore.FieldNumber},
		},
	}
}

func SeedBodiesSchema() docstore.CollectionSchema {
	return docstore.CollectionSchema{Namespace: Namespace, Collection: CollectionSeedBodies, Text: []string{"body"}}
}

type seedBodyDocument struct {
	Body string          `json:"body"`
	Doc  json.RawMessage `json:"doc,omitempty"`
}

type SeedBody struct {
	Body    string
	Doc     *attndoc.Doc
	DocJSON []byte
}

func (sb SeedBody) HasDoc() bool {
	return sb.Doc != nil && len(sb.DocJSON) > 0
}

func (sb SeedBody) ResolveDoc() attndoc.Doc {
	if sb.Doc != nil {
		return attndoc.CloneDoc(*sb.Doc)
	}
	return attndoc.ImportMarkdownKeepingSource(sb.Body)
}

func (sb SeedBody) SHA256() string {
	if sb.HasDoc() {
		return BodySHA256(string(sb.DocJSON))
	}
	return BodySHA256(sb.Body)
}

func (sb SeedBody) Stamp(id string) string {
	return fmt.Sprintf("<!-- attn-seed %s body-sha256 %s -->\n%s", id, sb.SHA256(), sb.Body)
}

func EncodeSeedBody(body string) ([]byte, error) {
	return json.Marshal(seedBodyDocument{Body: body})
}

func EncodeSeedBodyDoc(doc attndoc.Doc) ([]byte, SeedBody, error) {
	canonical, err := attndoc.MarshalCanonical(doc)
	if err != nil {
		return nil, SeedBody{}, err
	}
	parsed, err := attndoc.ParseStrict(canonical)
	if err != nil {
		return nil, SeedBody{}, err
	}
	return EncodeSeedBodyCanonical(parsed, canonical)
}

func EncodeSeedBodyCanonical(doc attndoc.Doc, canonical []byte) ([]byte, SeedBody, error) {
	derived := attndoc.ExportMarkdown(doc)
	encoded, err := json.Marshal(seedBodyDocument{
		Body: derived,
		Doc:  json.RawMessage(canonical),
	})
	if err != nil {
		return nil, SeedBody{}, err
	}
	cloned := attndoc.CloneDoc(doc)
	return encoded, SeedBody{
		Body:    derived,
		Doc:     &cloned,
		DocJSON: canonical,
	}, nil
}

func DecodeSeedBody(data []byte) (string, error) {
	var document seedBodyDocument
	err := json.Unmarshal(data, &document)
	return document.Body, err
}

func DecodeSeedBodyRaw(data []byte) (string, []byte, error) {
	var document seedBodyDocument
	if err := json.Unmarshal(data, &document); err != nil {
		return "", nil, err
	}
	if len(document.Doc) > 0 && string(document.Doc) != "null" {
		return document.Body, document.Doc, nil
	}
	return document.Body, nil, nil
}

func DecodeSeedBodyDoc(data []byte) (SeedBody, error) {
	var document seedBodyDocument
	if err := json.Unmarshal(data, &document); err != nil {
		return SeedBody{}, err
	}
	sb := SeedBody{Body: document.Body}
	if len(document.Doc) > 0 && string(document.Doc) != "null" {
		parsed := attndoc.ParseTolerant(document.Doc)
		if !parsed.RawFallback {
			canonical, err := attndoc.MarshalCanonical(parsed.Doc)
			if err != nil {
				return SeedBody{}, err
			}
			d := parsed.Doc
			sb.Doc = &d
			sb.DocJSON = canonical
		}
	}
	return sb, nil
}

func BodySHA256(body string) string { return fmt.Sprintf("%x", sha256.Sum256([]byte(body))) }

func Stamp(id, body string) string {
	return fmt.Sprintf("<!-- attn-seed %s body-sha256 %s -->\n%s", id, BodySHA256(body), body)
}

func ValidateBodyEdit(body string) error {
	if strings.TrimSpace(body) == "" {
		return protocol.Refuse(protocol.RefusalInvalidInput, "a body edit needs nonempty text; empty or whitespace-only bodies are refused")
	}
	return ValidateBody(body)
}

func ValidateBodyEditDoc(doc attndoc.Doc) error {
	canonical, err := attndoc.MarshalCanonical(doc)
	if err != nil {
		return protocol.Refuse(protocol.RefusalInvalidInput, "%v", err)
	}
	parsed, err := attndoc.ParseStrict(canonical)
	if err != nil {
		return protocol.Refuse(protocol.RefusalInvalidInput, "%v", err)
	}
	return ValidateBodyEdit(attndoc.ExportMarkdown(parsed))
}
