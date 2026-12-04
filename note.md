Chat accounts, the daemon side: a protocol client can now answer a chat harness's sign-in with a pasted code or address, see why a pasted address was refused, and install or remove a missing provider (agy) on the chat's machine, home or outpost.

attn requires Sigma protocol 6 (Sigma 965e71c). A Sigma sign-in now lasts only while a connection that started it is open, so the daemon holds its server connection for the sign-in's life, and cancels the sign-in once every client that started or joined it has left or switched profile.

Checked live on a non-production instance with Sigma main and no agy on Sigma's PATH: providers listed with names, agy installed in 5 s and removed, an install cancelled, an agy sign-in link kept past Sigma's 30 s idle grace and cancelled once its client left, and a ChatGPT address from another sign-in refused with Sigma's message.
