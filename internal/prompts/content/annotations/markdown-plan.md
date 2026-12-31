# The user's marks on a plan

{{subject}}

The user read this plan on their phone and marked {{count}} {{places}}:

{{entries}}---
Revise the plan where a mark asks for it, in place and before you answer. Then answer every mark, so the user sees under each paragraph what became of it:

attn review reply <mark> -m "<what you changed, or your answer>"

Add `--needs-user` when only the user can settle the mark. As a tool, call `review_reply({mark, text, needs_user})` in an `attn_record` script.
