# The build of an update gets three hours

An update from source stopped its build after an hour. With the Rust daemon a cold `make build-app` took 59 min 51 s on GitHub's macOS runner with 3 cores, so a slow Mac with an empty cache could never update. Both daemons now wait three hours; the measurement stands beside the number.

`ATTN_UPDATE_BUILD_TIMEOUT` sets another limit, as before.
