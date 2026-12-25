# The home move test passes on a Mac

Before a home moves, attn checks that the new machine keeps its programs running after logout, a setting that Linux calls linger. attn makes that check only on Linux. The test expected it on a Mac too, and failed there once the Rust job began to run it. Its two parts about linger now skip off Linux. The other three parts still run everywhere. Only a test changed.
