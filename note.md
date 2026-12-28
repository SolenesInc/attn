The two Linux machines that test attn's landings now keep a finished build for an hour.

mbx is the tool that shares compiled code between checkouts and deletes old build folders when the disk runs short. Until now it could delete a folder one minute after its build, while another step still had to copy the program out of it. That broke a `make install` on a Mac on 28 December. Our fork's new version, 2.6.0-fork.8, leaves a folder alone until an hour after its last use.

The setup script for these machines names the version and its checksum, so this change moves both. The Mac and the two development machines already run the same version.

The price is disk space: on a short disk, builds from the last hour stay, and mbx can free less at once.

To check it, a small program was built on each machine with mbx told that the disk was short, and a cleanup ran 5 seconds later:

| Machine | fork.7 | fork.8 |
| --- | --- | --- |
| landing-runner | program deleted | program kept |
| attn-linux | program deleted | program kept |
