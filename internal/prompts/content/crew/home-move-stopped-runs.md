These automation runs stopped before they finished, because their session ended, or their delivery was cancelled, while the move waited:

{{runs}}

Check whether each needs resuming. Read what its session did with `attn session transcript <session>`, and the automation's runs with `attn automation runs <automation>`. When a run's work is unfinished, start it again with `attn automation run <automation>`, adding `--pr-url <url>` for an automation that reviews a pull request.
