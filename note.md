attn's port of the Agent SDK now mirrors SDK 0.3.356 and Claude Code 2.1.356. Every recorded scenario was recorded again and matches the real SDK, and the oldest Claude Code that attn drives stays 2.1.349.

The port also gains a fix: after it refuses a session, it now stops Claude Code as the SDK does. Before, a Claude Code process that ignored the end of its input kept running. No attn chat reaches the refusals this concerns.

New SDK surface that attn does not port yet is marked `planned` and listed on seed s-fqf2ps.
