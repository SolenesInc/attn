A damaged picture in one terminal no longer ends the other terminals.

Terminals can show pictures. Many terminals share one host process, `attn-pty-host`, and it decodes them. A PNG with a colour palette whose length is not a multiple of three makes the `png` crate panic. The host is built so that a panic ends the process, so an 86-byte picture printed in one terminal ended every terminal on that host.

The host now refuses such a picture and the terminal goes on without it. The decoder had a `catch_unwind` for this case, but it never worked in the released host, because that build aborts on a panic. It is gone.

Running hosts keep the old decoder until an update replaces them.
