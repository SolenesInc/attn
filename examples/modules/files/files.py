"""The Files module's program: it reads folders for the module's tiles. The module's data holds the folder
of each tile, which is saved, and its selected path, which is not."""

import hashlib
import itertools
import json
import os
import sys

folders = {}
selections = {}


class Refused(Exception):
    pass


def say(line):
    print(json.dumps(line), flush=True)


def show(tile, folder):
    folders[tile] = folder
    say({"put": ["folders", tile], "value": folder})


def choose(tile, path):
    selections[tile] = path
    say({"put": ["selections", tile], "value": path})


def forget(tile):
    if selections.pop(tile, None):
        say({"remove": ["selections", tile]})


def name_of(path):
    return os.path.basename(path) or path


def size_of(path):
    return {} if os.path.isdir(path) else {"size": os.stat(path).st_size}


def entry(found):
    path = os.path.realpath(found.path) if found.is_symlink() else found.path
    try:
        return {"name": found.name, "path": path, "folder": found.is_dir(), **size_of(path)}
    except OSError:
        return {"name": found.name, "path": path, "folder": False}


def look(tile, folder=None, version=None):
    if folder and not os.path.isabs(folder):
        raise Refused("Give the folder's whole path, from /.")
    before = folders.get(tile, os.path.expanduser("~"))
    shown = folder or before
    while not os.path.isdir(shown):
        shown = os.path.dirname(shown)
    try:
        with os.scandir(shown) as found:
            entries = [entry(e) for e in found if not e.name.startswith(".")]
    except PermissionError:
        raise Refused(f"attn may not open {name_of(shown)}.")
    entries.sort(key=lambda e: (not e["folder"], e["name"].casefold()))
    if folders.get(tile) != shown:
        show(tile, shown)
        if os.path.dirname(before) == shown:
            choose(tile, before)
        else:
            forget(tile)
    now = hashlib.sha256(json.dumps([shown, entries]).encode()).hexdigest()
    chosen = {"selected": selections[tile]} if tile in selections else {}
    if now == version:
        return {"version": now, **chosen}
    parent = os.path.dirname(shown)
    return {"version": now, "folder": shown, "entries": entries, **chosen,
            **({"parent": parent} if parent != shown else {})}


def select(tile, path):
    choose(tile, path)
    say({"event": "selected", "value": {"path": path}, "tile": tile})


def selected(tile):
    path = selections.get(tile)
    if not path:
        raise Refused("Nothing is selected.")
    try:
        return {"path": path, **size_of(path)}
    except FileNotFoundError:
        raise Refused(f"{name_of(path)} is gone.")


COMMANDS = {"look": look, "select": select, "selected": selected}


def main():
    lines = map(json.loads, sys.stdin)
    early_runs = []
    for name, kept in (("folders", folders), ("selections", selections)):
        say({"get": [name]})
        for line in lines:
            if "got" in line:
                kept.update(line.get("value") or {})
                break
            early_runs.append(line)
    for line in itertools.chain(early_runs, lines):
        if "run" in line:
            try:
                if "tile" not in line:
                    raise Refused("Each Files tile has its own selection: name the tile with attn tile call.")
                result = COMMANDS[line["command"]](line["tile"]["id"], **line["args"])
                say({"run": line["run"], "outcome": "ok", **({"result": result} if result else {})})
            except (OSError, Refused) as why:
                say({"run": line["run"], "outcome": "refused", "reason": str(why)})


if __name__ == "__main__":
    main()
