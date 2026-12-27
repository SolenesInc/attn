# The record of a gate run says which step failed

Each gate run leaves a file with the seconds of its steps. A step that failed now has `"failed": true`, so it can be counted how often a check alone stops a landing.

```json
{"name": "check-rust", "seconds": 121, "failed": true}
```
