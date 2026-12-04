**The Attn Stack: start an attn-workflow process by typing its name.** A new setting, `attn_stack_enabled` (off by default), installs six skills beside attn-workflow in each harness's skills folder: `/a-discuss`, `/a-align`, `/a-plan`, `/a-prototype`, `/a-debug` and `/a-correct` in Claude Code (`$a-…` in Codex). Each opens one attn-workflow process. Turning it off removes only the files attn wrote. With it off, attn installs exactly what it did before.

The new **Settings → Skills** page shows what attn writes into the harness skill folders. The attn-workflow card has its own install, and `attn workflow install` now does the same from the CLI: the skill alone, with no roles, and delegation left off. The Attn Stack's card sits inside it and stays locked until attn-workflow is installed. A failed install comes back as the refusal of the write, with Retry on the card that failed. `SettingRow` in attn-ui can now nest blocks inside its card.

attn-workflow missing, install failed, off, on (non-production instance, Linux under Xvfb):

![missing](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d8efd4923b9fa6767c3ae98b7fbe89dd6ba03b378884b74500db401ec0b28164.png)
![install failed](https://land-feed.caketroll.cloud/m/SolenesInc/attn/90b3664e7cc4957827643c3c3096a838e6ae8e51d1c6f422a9fd548b42084eb7.png)
![off](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c8edaf4a9c081b835ade751522a806b2ce0193e376329e717b30d0669eba5021.png)
![on](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bbea8d3b230c3fbbbb27482d67ac1dd7c5fc3817fd56c05156f5c226cd932dee.png)
