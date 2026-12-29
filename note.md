The Mac app builds again with the bash 3.2 that macOS ships.

Since c094e2fc2c, `make` and the release build stopped on such a Mac with "attn-app's input root (native/.cargo) is missing". Bash 3.2 reads braces in an array that `local` assigns as one string. The list is now declared first and assigned after. A Mac with a newer bash first on its PATH was not affected.
