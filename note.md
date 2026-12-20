Behind `modules_enabled`: an error in a module screen's draw or handler now reaches the agent that changed the module. The app sends each module screen's script report to the home (`module_screen_report`, beside `view_script_report`), and `attn module show` says for each screen of the running version whether a window shows it and lists each problem with its line and how to fix it. Before this, a handler that raised showed the person nothing and told nobody.

The home keeps reports in memory per app connection and profile; a version without the problem, a hidden screen or a closed connection drops it. The phone sends none yet.

![The Feed tile after its handler raised: it looks unchanged, while attn module show names feed.luau line 11](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a059d15def5e8aafa6aa8bd893ca37b6b9794699a46d59a568574b2f897cf7ba.png)
