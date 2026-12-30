`TestAModuleScreenShowsAnOutpostsFileFromThere` in `cmd/attnd/module_file_outpost_stack_test.go` still docked and asserted the old untagged `{path, machine}` subject shape after `437f050a2e` moved `attn open` to tagged `{"attn": "file", "path": ..., "machine": ...}` values.

Updated both `subject` and `of(path)` in that test to include `"attn": "file"`.
