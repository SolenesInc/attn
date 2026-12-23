A native landing from a Mac now gets its Linux clippy from GitHub, on a temporary `land-clippy/` branch, instead of from a landing runner the clone had to name. A Mac without a runner got no verdict, which is how `b96f9aa39` turned main's Linux Native job red.

The gate still never waits for it. Rejecting `b96f9aa39` took 172 s, and its own gate had run 357 s. A gate that finishes first still leaves the check to CI. CI's Native job and this check share one action, `.github/actions/native-clippy`.
