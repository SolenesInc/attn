# mbx on the Linux test machines no longer reuses build script results

landing-runner and attn-linux could give one checkout a generated file that names a file of another checkout, and the build then held that other checkout's code. Our mbx keeps such files apart only in a folder with a `.git`, and the synced checkouts there have none.

The machines now have `build_script_execution = false`, as oma, ai-sandbox and the Mac already do. Both are provisioned with it since 02:48 UTC. mbx ran there without it from 02:20 UTC. A scan of all build folders on both machines found no file that names another checkout.
