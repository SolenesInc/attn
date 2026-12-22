Main's check on how much work every `attn` command does before it starts is green again: about 4,249 package-init allocations on Linux, from about 4,514, against a limit of 4,500.

The approved-tools change (b278ac7b91) crossed the limit, but main was already within 7 allocations of it. So this undoes that cost and also makes the generated command placements map, 247 allocations that only the daemon reads, build on first use. Behaviour is unchanged.
