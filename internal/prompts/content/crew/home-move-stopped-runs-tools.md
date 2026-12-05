These automation runs stopped before they finished, because their session ended, or their delivery was cancelled, while the move waited:

{{runs}}

Check whether each needs resuming. Read what its session did with `session_transcript({id: "<session>"})`, and the automation's runs with `automation_runs({id: <automation>})`. When a run's work is unfinished, start it again with `automation_run({id: <automation>})` in a script for `attn_do`, adding `pr_url` for an automation that reviews a pull request.
