attn ships a guide that teaches an agent to build a feature map for a user's product: how to start the product, and how to try each feature. An agent that follows it now writes two short files for each feature instead of one long page. A **card** says what the feature is, lists the ways into it, and names its traps. A file of **checks** tries the feature on the running product, so a step that went wrong shows as a failure and no longer misleads the next agent.

```mermaid
flowchart LR
  guide["The guide<br/>feature-map.md"] --> card["A card to read<br/>notes.md is the example"]
  guide --> checks["Checks that run<br/>notes.drive is the example"]
  checks --> own["The product's own test tool,<br/>when it has one"]
  checks --> runner["drive.sh,<br/>when it has none"]
```

The guide brings a finished example for an invented notes app, and `drive.sh`, a small Bash program that runs such checks:

```
$ drive.sh notes
notes
  ✓ notes add puts a note in the list
  ✓ notes remove drops one note and keeps the other notes
  ✓ notes remove fails on a missing note and names that note
```

Two agents tried a nearly final version on copies of other repositories. One mapped a feature of a command-line gateway that had no map, with 16 checks. The other turned a feature of a web app from prose steps into 14 checks, and used the app's own browser tool instead of `drive.sh`. Each then broke the product on purpose, and the right check failed.

A user who already has a map in prose keeps it. The guide tells the agent to offer to convert it. Scripts that start a product or press its buttons are not included, because they differ for every product.

The guide for implementing a change now tells agents to run the checks of the features they touch, and to try by hand only what no check covers.
