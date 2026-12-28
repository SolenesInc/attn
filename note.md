# Build attn's Blood tools with Blood 0.0.26

Blood 0.0.26 came out today and refuses any checkout that pins an older version. On a machine whose Blood was updated, every tool under `blood/` stopped:

```
blood: ./workspace.blood pins Blood 0.0.25, which is older than the minimum allowed checkout pin 0.0.26
```

That took the `drive-attn` checks with it, and the landing gate's Blood check. The pin, the lock file and CI's setup step are now at 0.0.26.

0.0.26 also wants a package to declare what it uses directly. `wsctl` opens its own TLS handshake, so it now lists `tls.io`, with the rights that the workspace granted through `http` before. No tool behaves differently.
