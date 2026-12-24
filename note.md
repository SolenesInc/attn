Fixes review bug 54c1a2f: the keychain write on macOS now starts security(1) through StdCommand::spawn. rust.yml's job stops after 60 minutes (healthy: 13 min macOS, 19.5 min Linux).
