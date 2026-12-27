The store of built daemons on a machine now stays under 60 GB.

Each version of the daemon that a test or landing builds is kept, so the next one with the same sources does not build it again. Until now it went only after 7 days without use. On ai-sandbox that was 145 programs and 70 GB, and the busiest day added 69 GB.

The store now drops the ones unused for longest after each build. The newest always stays. No stored daemon was asked for more than 6.8 hours after its build, and the busiest 6.8 hours made 37 GB. A daemon that is dropped is built again when needed.
