Test only. The test that runs an ask's blocks on another machine uses the bash 3.2 of macOS again, which 8bf96bc9d5 had taken out.

Such blocks do work on a Mac outpost with that bash. The test failed because its clock stood still while attn gave the shell two seconds to turn bracketed paste on.
