Run on an ask now types a block of several lines one command per line in macOS's /bin/bash 3.2, instead of joining them into one broken line.

That bash has no bracketed paste. attn now types each newline and tab after Ctrl-V (quoted-insert), so the lines stay apart and the user's Enter runs them as written. attn still doesn't press Enter for such a block: bash 3.2 runs `PROMPT_COMMAND` between the lines, so the run's marks would report the first line's status for the whole block. Shells with bracketed paste are unchanged.

Checked live on a non-production instance: the bash 3.2 block was typed and not run, and Enter ran all three lines; the zsh and one-line blocks ran and reported as before.
