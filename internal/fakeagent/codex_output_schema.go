package fakeagent

import (
	"encoding/json"
	"fmt"
	"os"
	"slices"
	"strings"
)

// Receipt: codex-cli 0.172.0 answers these refusals, word for word, for a schema strict mode refuses (seed s-2qpw3x).
func codexSchemaRefusal(path string) string {
	raw, err := os.ReadFile(path)
	if err != nil {
		return "codex exec could not read its --output-schema: " + err.Error()
	}
	var schema map[string]any
	if err := json.Unmarshal(raw, &schema); err != nil {
		return "codex exec --output-schema is not a JSON object: " + err.Error()
	}
	problem := strictSchemaProblem(schema, "schema")
	if problem == "" {
		return ""
	}
	refusal, _ := json.Marshal(map[string]any{
		"type": "error",
		"error": map[string]any{
			"message": "Invalid schema for response_format 'codex_output_schema': " + problem,
			"type":    "invalid_request_error", "param": "text.format.schema", "code": "invalid_json_schema",
		},
		"status": 400,
	})
	return string(refusal)
}

func strictSchemaProblem(schema map[string]any, at string) string {
	if properties, ok := schema["properties"].(map[string]any); ok {
		if schema["additionalProperties"] != false {
			return fmt.Sprintf("'%s.additionalProperties' is required to be supplied and to be false when strict is true.", at)
		}
		var required []string
		if list, ok := schema["required"].([]any); ok {
			for _, name := range list {
				if s, ok := name.(string); ok {
					required = append(required, s)
				}
			}
		}
		var missing []string
		for name := range properties {
			if !slices.Contains(required, name) {
				missing = append(missing, "'"+name+"'")
			}
		}
		if len(missing) > 0 {
			slices.Sort(missing)
			return fmt.Sprintf("In context=(%s), 'required' is required to be supplied and to be an array including every key in properties. Missing %s.",
				strings.TrimPrefix(strings.TrimPrefix(at, "schema"), "."), strings.Join(missing, ", "))
		}
		for name, property := range properties {
			if nested, ok := property.(map[string]any); ok {
				if problem := strictSchemaProblem(nested, at+".properties."+name); problem != "" {
					return problem
				}
			}
		}
	}
	if items, ok := schema["items"].(map[string]any); ok {
		return strictSchemaProblem(items, at+".items")
	}
	return ""
}
