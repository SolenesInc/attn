The native-codex-shared scenario waits until the conversation id is whole before it reads it.

The scenario waited for "Conversation mock-" and then read the id behind it. macOS hands a terminal its output in pieces of 1,024 bytes, and at the window's width an edge can fall inside the id. The scenario then read half an id and failed with "the terminal shows its conversation". It now waits for the prompt, which the mock draws after the id.

It failed once in 12 runs in the macOS VM. With the mock made to pause inside the id, the old scenario fails 3 of 3 runs and this one passes 3 of 3. Without the pause this one passes 5 of 5.
