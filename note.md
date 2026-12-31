A Claude chat that ends after 15 idle minutes is no longer asked for its usage in the same step.

The question raced the end of the program. When the end won, the question was lost, yet it counted as asked, so no Claude chat asked for the weekly limit again for 5 minutes. On CI's Linux it sometimes won, which made `idle_compaction::as_recorded` fail.

The question and the end now go by the same rule, so a step that ends the agent does not ask. The recorded play is new because the question now comes after the person's next run.
