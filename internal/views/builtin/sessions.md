:::data attn="sessions"
:::

:::controls
new-session
follow
:::

{all_settled}

## Asks

:::list asks count
lead: ?
title: {from}: {subject}
press: open
:::

## Your turn

:::list turns count
lead: {state}
title: {name}
sub: {activity}
aside: {turn_opened_at|ago}
press: open
:::

::::each groups
## {label}

:::list rows
lead: {state}
title: {name}
sub: {activity}
press: open
:::
::::

## Waiting

:::list waits count
lead: {mark}
title: {tender}: {next}
sub: {said}
aside: {deadline|ago}
press: open
controls: wake-now, resume-here, hand-over, cancel-wait
:::

## Ended waits

:::list ended_waits foldable count
lead: {mark}
title: {tender}: {next}
sub: {said}
aside: {ended_at|ago}
press: open
:::

## Snoozed

:::list snoozed foldable count
lead: {state}
title: {name}
aside: {snoozed_until|ago}
press: open
controls: unsnooze
:::
