When GitHub has no Mac for the iPhone app's build, the build now starts again by itself. Until now it was lost, and nobody heard about it.

A job in the TestFlight workflow already watched for lost builds. It waited for GitHub to call the build `cancelled`, which is the word GitHub's website and API show. Inside the workflow, GitHub uses another word, `abandoned`, which its docs leave out. So neither the retry nor the Discord alert ran.

```mermaid
flowchart LR
  U[Build ends] -->|success or skipped| Q[Nothing to do]
  U -->|a step failed| D[Alert Discord]
  U -->|any other word| R[Retry job reads GitHub's reason]
  R -->|no Mac was free| S[Start the build again, up to 20 tries]
  R -->|replaced, or a person cancelled it| Q
  R -->|tries used up, or a reason it does not know| D
```

The retry job now looks at every ending except a success, a skip and a failure, so another new word from GitHub cannot silence it. It also prints what GitHub reported. If GitHub finds no machine for the retry job itself, Discord hears about it.
