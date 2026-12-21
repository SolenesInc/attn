# One switch for surfaces, views and Home

**Settings → Experimental** had two switches, Views and Surfaces. Now it has one: **Surfaces** (`surfaces_enabled`), which covers surfaces, views and Home as a desktop. If either switch was on, Surfaces is on after the update, with nothing to touch. Module screens still need **Modules** too.

| Surfaces | Modules | Home |
|---|---|---|
| off | either | the old home screen |
| on | off | a desktop of three views |
| on | on | modules draw attn and Pull requests; Sessions stays a view |

- Sessions stays a view because the Sessions module now draws the whole sidebar, which is no Home tile. A Sessions module you dock on Home yourself stays yours.
- When Home turns from views to modules, a screen you also added yourself keeps its place. Before, that extra tile stopped the whole change.
- While modules draw a Home tile, `attn view show` refuses to add its view to Home, because the next change of Home would remove it. Your edits of the attn and Pull requests views show on Home again when Modules is off.
- Agents get one way for each job: work for one task goes to a surface; a view is for a tile their own Luau script draws, or for changing a view on Home.

![Home after the update, with a Sessions module the person had docked](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9c24c2fd7df9f97b5eedca7338eb776a9d5fecf9ce1a9d5e7aef55bab5dd819b.png)
![A surface and the Kanban after the update](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ddd51273d2ba9ed8637af07f6d3f10cdd497284a8a5b8bb38b8d9b12258b27f7.png)
![Home with Surfaces off](https://land-feed.caketroll.cloud/m/SolenesInc/attn/adcbdee25610a3eae638609e9c351ed2b52465cb8ede6d60bcde37581667256f.png)
