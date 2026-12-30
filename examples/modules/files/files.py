"""The Files module's program: it reads folders for the module's tiles. The module's data holds the folder
of each tile, which is saved, and its selected item, which is not."""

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


def path_of(value):
    if isinstance(value, dict):
        return value.get("path")
    return value if isinstance(value, str) else None


def item_of(value):
    if isinstance(value, dict) and value.get("attn") in ("file", "folder") and isinstance(value.get("path"), str):
        return {"attn": value["attn"], "path": value["path"]}
    if isinstance(value, str):
        return {"attn": "folder" if os.path.isdir(value) else "file", "path": value}
    return None


def show(tile, folder):
    folders[tile] = folder
    say({"put": ["folders", tile], "value": {"attn": "folder", "path": folder}})


def choose(tile, kind, path):
    item = {"attn": kind, "path": path}
    selections[tile] = item
    say({"put": ["selections", tile], "value": item})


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
        if found.is_dir():
            return {"name": found.name, "folder": path}
        return {"name": found.name, "file": path, **size_of(path)}
    except OSError:
        return {"name": found.name, "file": path}


def selected_value(item):
    return {item["attn"]: item["path"]}


def look(tile, folder=None, version=None, subject=None):
    folder_path = path_of(folder)
    subject_path = subject.get("path") if isinstance(subject, dict) and subject.get("attn") == "folder" else None
    before = folders.get(tile, subject_path or os.path.expanduser("~"))
    shown = folder_path or before
    while not os.path.isdir(shown):
        shown = os.path.dirname(shown)
    try:
        with os.scandir(shown) as found:
            entries = [entry(e) for e in found if not e.name.startswith(".")]
    except PermissionError:
        raise Refused(f"attn may not open {name_of(shown)}.")
    entries.sort(key=lambda e: ("folder" not in e, e["name"].casefold()))
    if folders.get(tile) != shown:
        show(tile, shown)
        if os.path.dirname(before) == shown:
            choose(tile, "folder", before)
        else:
            forget(tile)
    now = hashlib.sha256(json.dumps([shown, entries]).encode()).hexdigest()
    chosen = {"selected": selected_value(selections[tile])} if tile in selections else {}
    if now == version:
        return {"version": now, **chosen}
    parent = os.path.dirname(shown)
    return {"version": now, "folder": shown, "entries": entries, **chosen,
            **({"parent": parent} if parent != shown else {})}


def select(tile, file=None, folder=None):
    if file and folder:
        raise Refused("Give file or folder, not both.")
    if file:
        kind, path = "file", file["path"]
    elif folder:
        kind, path = "folder", folder["path"]
    else:
        raise Refused("Give file or folder to select.")
    choose(tile, kind, path)
    say({"event": "selected", "value": {kind: path}, "tile": tile})


def selected(tile):
    item = selections.get(tile)
    if not item:
        raise Refused("Nothing is selected.")
    kind, path = item["attn"], item["path"]
    try:
        return {kind: path, **size_of(path)}
    except FileNotFoundError:
        raise Refused(f"{name_of(path)} is gone.")


COMMANDS = {"look": look, "select": select, "selected": selected}


def main():
    lines = map(json.loads, sys.stdin)
    early_runs = []
    for name in ("folders", "selections"):
        say({"get": [name]})
        for line in lines:
            if "got" in line:
                raw = line.get("value") or {}
                if name == "folders":
                    for k, v in raw.items():
                        p = path_of(v)
                        if p:
                            folders[k] = p
                else:
                    for k, v in raw.items():
                        item = item_of(v)
                        if item:
                            selections[k] = item
                break
            early_runs.append(line)
    for line in itertools.chain(early_runs, lines):
        if "run" in line:
            try:
                if "tile" not in line:
                    raise Refused("Each Files tile has its own selection: name the tile with attn tile call.")
                args = line["args"]
                if line["command"] == "look":
                    result = look(line["tile"]["id"], subject=line["tile"].get("subject"), **args)
                else:
                    result = COMMANDS[line["command"]](line["tile"]["id"], **args)
                say({"run": line["run"], "outcome": "ok", **({"result": result} if result else {})})
            except (OSError, Refused) as why:
                say({"run": line["run"], "outcome": "refused", "reason": str(why)})


if __name__ == "__main__":
    main()
