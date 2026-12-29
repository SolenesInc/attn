The drive-attn feature checks now run on a Mac. Several assumed GNU tools, bash as the login shell, a Linux-sized screen or an unresolved `/tmp`, so they failed for reasons unrelated to attn.

```
date -d, stat -c, sed -i        ->  jq dates, wc -c, sed -i.old
$((40 + 1)) typed into a shell  ->  printf, because the login shell may be fish
wc output compared as text      ->  padding stripped
home.drive window 2000x1000     ->  1600x1000
/tmp run folder                 ->  resolved to /private/tmp, so agents are found by folder
```

Run on macOS at 0a2fa1c46: harnesses 49/49 on a fresh instance, callouts 18, agent-state 22, home 21, queue-flow 31, none failing.
