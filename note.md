The harness doc now says how attnx 0.1.9 compacts a chat. No product code changes.

attnx used to stop a run at the limit of its model while a summary was written. Now it writes the summary beside the run and puts it in place at the limit. For attn this means:

| Moment | What attn gets from attnx |
| --- | --- |
| The summary is being written | Nothing |
| The chat reaches the limit, and the summary is there | A `compaction` item that has already ended |
| The chat reaches the limit first | An open `compaction` item, which ends when the summary is there |
| Someone stops the run during that wait | The item ends as `aborted`, and the next run uses the summary |
| The summary ends after its run | A `modelCalled` event outside any run, which the note on what the balance paid does not count |

attn shows a compaction that arrives already ended, so it needs no change.
