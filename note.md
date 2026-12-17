Settings → Experimental gains **Chromium browser tiles** (off by default). Turning it on makes the daemon download CEF 158.0.7's engine (141 MB, pinned by sha256 in `internal/chromium/engine.lock`) into `<data dir>/programs/chromium`, and the switch's notice says when it is in. Pages still run on WebKit; the Chromium host is the next slice.

Development builds now carry five small `attn-app Helper*.app` programs (2.4 MB in all) that load the downloaded engine; release builds carry none until their signing is decided. The chat-agent downloader's fetch, digest check and staged install moved to `internal/download`, unchanged, so both share it.

![The engine notice under the Chromium switch](https://land-feed.caketroll.cloud/m/SolenesInc/attn/21a734d46a0a031a27d14ec2334da4728a756c38f739e2dc8756c9cd80369e0d.png)
