# A failed host test ends its agents on Ubuntu too

When a Rust test of the terminal host fails or is killed on Ubuntu, the agent processes it started now end with it.

A small shell script ends them: it kills each agent's process group, then the host. Ubuntu's `sh` is dash, and dash's `kill` refuses the form the script used, so the agents kept running on the test machines. The script now uses a form that dash and bash both accept.

```diff
-  for agent in $(pgrep -P "$pid"); do kill -KILL -- "-$agent"; done
+  for agent in $(pgrep -P "$pid"); do kill -KILL "-$agent"; done
```

On an Ubuntu machine, with a stand-in host and agent, the old script left the agent and its child running. The new one left nothing.
