Two new example modules, a file browser and a table viewer, in `examples/modules/files` and `examples/modules/table`. An agent can ask the browser which file is selected and wait for the next one, and Enter on a .csv opens it in the viewer, which reads 150,000 rows a page at a time. A module tile opened for a file is now titled by the file's name, and `attn.scrollIntoView` reaches the rows of a `ui.virtualList`.

![c18](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2338febe23fd1ce3d14e0c099f72d519b6168c63e5e4a872d1d3d7e9e44447b3.webm)
