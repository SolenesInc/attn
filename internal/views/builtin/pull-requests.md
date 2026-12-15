:::data attn="pull-requests"
:::

:::controls
refresh
:::

{polling_off}{empty}

## Yours

:::list yours count
lead: {role_mark}
title: {heading} {title}
aside: {updated_said} {approved_mark} {queue_said} {ci}
press: open
controls: new-session, choose-harness, approve, merge, mute, mute-author
:::

## Review requested {review_count}

::::each review
### {name}

:::list rows foldable
lead: {role_mark}
title: #{number} {title}
aside: {updated_said} {approved_mark} {queue_said} {ci}
group-aside: {count} review
group-controls: mute-repo
press: open
controls: new-session, choose-harness, approve, merge, mute, mute-author
:::
::::
