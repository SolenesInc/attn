# App acceptance builds the app with a debug attnd

The build job compiled the release attnd from nothing in each run. With the debug one, building the app tree takes 625 s instead of 1,529 s (cold Rust cache in both), and the packed tree is 346 MB. All acceptance scenarios pass on Linux with it (run 51997753212). The macOS job uses the same build step and was not run.

The release preflight still builds the release attnd.
