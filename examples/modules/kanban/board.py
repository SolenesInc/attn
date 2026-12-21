#!/usr/bin/env python3
"""The Kanban module's program: it keeps the board's cards in the module's kept data, holds the
board's rules, and draws the board as a surface that attn draws."""

import datetime
import itertools
import json
import re
import sys

LANES = [("todo", "Todo"), ("doing", "Doing"), ("done", "Done")]
DONE = "done"
TONES = ["accent", "success", "warning", "muted", "normal"]
KEYS = {
    "Enter": "open",
    "Space": "done",
    "Backspace": "delete",
    "Delete": "delete",
    "Left": "left",
    "Right": "right",
    "Up": "up",
    "Down": "down",
}
TAG = re.compile(r"(?:^|\s)#([\w-]+)")

cards = {}
opened = None


def say(line):
    sys.stdout.write(json.dumps(line, separators=(",", ":")) + "\n")
    sys.stdout.flush()


def put(card_id):
    say({"put": ["cards", card_id], "value": cards[card_id]})


def title_of(card):
    return re.sub(r"\s+", " ", TAG.sub(" ", card["title"])).strip() or card["title"]


def tags_of(card):
    return TAG.findall(card["title"])


def tone_of(tag):
    return TONES[sum(tag.encode()) % len(TONES)]


def in_lane(lane):
    return sorted((c for c in cards.items() if c[1]["lane"] == lane), key=lambda c: (c[1]["order"], c[0]))


def order_at(lane, before, moving=None):
    """The order a card takes in lane before the card before, or at the end."""
    others = [c for c in in_lane(lane) if c[0] != moving]
    if before is None or before not in [c[0] for c in others]:
        return others[-1][1]["order"] + 1.0 if others else 1.0
    i = [c[0] for c in others].index(before)
    hi = others[i][1]["order"]
    lo = others[i - 1][1]["order"] if i > 0 else hi - 2.0
    return (lo + hi) / 2.0


def today():
    return datetime.date.today().isoformat()


def day_of(text):
    text = text.strip().lower()
    now = datetime.date.today()
    if text == "":
        return ""
    if text == "today":
        return now.isoformat()
    if text == "tomorrow":
        return (now + datetime.timedelta(days=1)).isoformat()
    days = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"]
    if text in days:
        ahead = (days.index(text) - now.weekday() - 1) % 7 + 1
        return (now + datetime.timedelta(days=ahead)).isoformat()
    try:
        return datetime.date.fromisoformat(text).isoformat()
    except ValueError:
        return None


def new_id(prefix, taken):
    n = 1
    while f"{prefix}{n}" in taken:
        n += 1
    return f"{prefix}{n}"


def card_node(card_id, card):
    done = card.get("done", False)
    subs = card.get("subtasks", {})
    marks = [{"id": f"{card_id}.tag.{tag}", "k": "badge", "p": {"text": tag, "tone": tone_of(tag)}} for tag in tags_of(card)]
    if subs:
        ticked = sum(1 for s in subs.values() if s.get("done"))
        marks.append({"id": f"{card_id}.subs", "k": "badge", "p": {"text": f"☰ {ticked}/{len(subs)}", "tone": "muted"}})
    if card.get("notes"):
        marks.append({"id": f"{card_id}.notes", "k": "badge", "p": {"text": f"✎ {len(card['notes'])}", "tone": "muted"}})
    head = [
        {"id": f"{card_id}.check", "k": "check", "p": {"checked": done, "actions": {"change": "done"}}},
        {"id": f"{card_id}.title", "k": "text", "p": {"text": title_of(card), **({"tone": "muted"} if done else {})}},
    ]
    children = [{"id": f"{card_id}.head", "k": "row", "p": {"gap": "small"}, "c": head}]
    if marks:
        children.append({"id": f"{card_id}.marks", "k": "row", "p": {"gap": "small"}, "c": marks})
    if card.get("due"):
        late = card["due"] < today() and not done
        children.append({"id": f"{card_id}.due", "k": "date", "p": {"value": card["due"], "tone": "error" if late else "muted"}})
    return {
        "id": card_id,
        "k": "card",
        "p": {"drag": True, "keys": KEYS, "actions": {"press": "open"}},
        "c": children,
    }


def lane_node(lane, name):
    held = in_lane(lane)
    head = [{"id": f"{lane}.name", "k": "text", "p": {"text": name}},
            {"id": f"{lane}.count", "k": "text", "p": {"text": str(len(held)), "tone": "muted"}}]
    if lane == DONE:
        head.append({"id": f"{lane}.mark", "k": "text", "p": {"text": "✓", "tone": "success"}})
    children = [{"id": f"{lane}.head", "k": "row", "p": {"gap": "small"}, "c": head}]
    children += [card_node(card_id, card) for card_id, card in held]
    children.append({"id": f"{lane}.new", "k": "field", "p": {"placeholder": "+ Add card", "clears": True, "actions": {"submit": "add"}}})
    return {"id": lane, "k": "col", "p": {"well": True, "grow": True, "gap": "small", "drop": "move"}, "c": children}


def details_node(card_id):
    card = cards[card_id]
    notes = card.get("notes", {})
    subs = card.get("subtasks", {})
    children = [
        {"id": f"details.{card_id}.title", "k": "field", "p": {"value": card["title"], "placeholder": "Title, with #tags", "actions": {"submit": "rename"}}},
        {"id": f"details.{card_id}.due", "k": "field", "p": {"value": card.get("due", ""), "placeholder": "Due: YYYY-MM-DD, today, tomorrow or a weekday", "actions": {"submit": "due"}}},
        {"id": "details.subtasks", "k": "col", "p": {"head": "Subtasks", "gap": "small"}, "c": [
            *[{"id": f"details.sub.{key}", "k": "check", "p": {"label": sub["text"], "checked": sub.get("done", False), "actions": {"change": "tick"}}}
              for key, sub in sorted(subs.items())],
            {"id": f"details.{card_id}.sub.new", "k": "field", "p": {"placeholder": "+ Add subtask", "clears": True, "actions": {"submit": "subtask"}}},
        ]},
        {"id": "details.notes", "k": "col", "p": {"head": "Notes", "gap": "small"}, "c": [
            *[{"id": f"details.note.{key}", "k": "text", "p": {"text": text}} for key, text in sorted(notes.items())],
            {"id": f"details.{card_id}.note.new", "k": "field", "p": {"placeholder": "+ Add a note", "clears": True, "actions": {"submit": "note"}}},
        ]},
        {"id": "details.actions", "k": "row", "p": {"gap": "small"}, "c": [
            {"id": "details.delete", "k": "button", "p": {"label": "Delete card", "look": "danger", "actions": {"press": "delete"}}},
            {"id": "details.close", "k": "button", "p": {"label": "Close", "look": "quiet", "actions": {"press": "close"}}},
        ]},
    ]
    return {"id": "details", "k": "col", "p": {"head": "Card", "well": True, "grow": True, "gap": "normal"}, "c": children}


def draw():
    open_count = sum(1 for c in cards.values() if not c.get("done"))
    done_count = len(cards) - open_count
    top = [
        {"id": "head", "k": "row", "p": {"gap": "normal"}, "c": [
            {"id": "head.title", "k": "text", "p": {"text": "Kanban"}},
            {"id": "head.counts", "k": "text", "p": {"text": f"{open_count} open · {done_count} done", "tone": "muted"}},
        ]},
    ]
    lanes = [lane_node(lane, name) for lane, name in LANES]
    if opened in cards:
        lanes.append(details_node(opened))
    top.append({"id": "lanes", "k": "row", "p": {"gap": "small"}, "c": lanes})
    say({"surface": "board", "nodes": [{"id": "main", "k": "col", "p": {"gap": "normal"}, "c": top}]})


class Refused(Exception):
    pass


def card_named(args):
    card_id = args.get("card") or args.get("dragged") or args.get("id")
    if card_id in cards:
        return card_id
    if isinstance(card_id, str) and card_id.startswith("details."):
        parts = card_id.split(".")
        if len(parts) >= 3:
            if parts[1] in cards:
                return parts[1]
            raise Refused(f"no card {parts[1]}")
        if opened in cards:
            return opened
    if isinstance(card_id, str) and card_id.split(".")[0] in cards:
        return card_id.split(".")[0]
    raise Refused(f"no card {card_id}")


def set_lane(card_id, lane, before=None):
    card = cards[card_id]
    card["order"] = order_at(lane, before, moving=card_id)
    card["lane"] = lane
    card["done"] = lane == DONE


def run(command, args):
    global opened
    if command == "add":
        lane = args.get("lane") or str(args.get("id", "")).removesuffix(".new") or "todo"
        if lane not in dict(LANES):
            raise Refused(f"no lane {lane}: the lanes are todo, doing and done")
        text = str(args.get("text", "")).strip()
        if not text:
            raise Refused("a card needs a title")
        card_id = new_id("c", cards)
        cards[card_id] = {"title": text, "lane": lane, "order": order_at(lane, None), "done": lane == DONE,
                          "added": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")}
        put(card_id)
    elif command == "move":
        card_id = card_named(args)
        lane = args.get("lane") or args.get("id")
        if lane not in dict(LANES):
            raise Refused(f"no lane {lane}: the lanes are todo, doing and done")
        before = args.get("before")
        if isinstance(before, str) and before.endswith(".head"):
            held = [c[0] for c in in_lane(lane) if c[0] != card_id]
            before = held[0] if held else None
        set_lane(card_id, lane, before)
        put(card_id)
    elif command in ("left", "right"):
        card_id = card_named(args)
        names = [lane for lane, _ in LANES]
        at = names.index(cards[card_id]["lane"]) + (1 if command == "right" else -1)
        if not 0 <= at < len(names):
            raise Refused(f"there is no lane to the {command}")
        set_lane(card_id, names[at])
        put(card_id)
    elif command in ("up", "down"):
        card_id = card_named(args)
        lane = cards[card_id]["lane"]
        ids = [c[0] for c in in_lane(lane)]
        at = ids.index(card_id)
        if command == "up":
            if at == 0:
                raise Refused("the card is at the top")
            cards[card_id]["order"] = order_at(lane, ids[at - 1], moving=card_id)
        else:
            if at == len(ids) - 1:
                raise Refused("the card is at the bottom")
            cards[card_id]["order"] = order_at(lane, ids[at + 2] if at + 2 < len(ids) else None, moving=card_id)
        put(card_id)
    elif command == "done":
        card_id = card_named(args)
        card = cards[card_id]
        checked = args.get("checked", not card.get("done", False))
        set_lane(card_id, DONE if checked else ("todo" if card["lane"] == DONE else card["lane"]))
        card["done"] = bool(checked)
        put(card_id)
    elif command == "open":
        opened = card_named(args)
    elif command == "close":
        opened = None
    elif command == "rename":
        card_id = card_named(args)
        text = str(args.get("text", "")).strip()
        if not text:
            raise Refused("a card needs a title")
        cards[card_id]["title"] = text
        put(card_id)
    elif command == "due":
        card_id = card_named(args)
        day = day_of(str(args.get("text", args.get("due", ""))))
        if day is None:
            raise Refused("a due date is YYYY-MM-DD, today, tomorrow or a weekday")
        if day:
            cards[card_id]["due"] = day
        else:
            cards[card_id].pop("due", None)
        put(card_id)
    elif command == "delete":
        card_id = card_named(args)
        del cards[card_id]
        if opened == card_id:
            opened = None
        say({"remove": ["cards", card_id]})
    elif command == "note":
        card_id = card_named(args)
        text = str(args.get("text", "")).strip()
        if not text:
            raise Refused("a note needs text")
        notes = cards[card_id].setdefault("notes", {})
        notes[f"n{len(notes) + 1:04d}"] = text
        put(card_id)
    elif command == "subtask":
        card_id = card_named(args)
        text = str(args.get("text", "")).strip()
        if not text:
            raise Refused("a subtask needs text")
        subs = cards[card_id].setdefault("subtasks", {})
        subs[f"s{len(subs) + 1:04d}"] = {"text": text, "done": False}
        put(card_id)
    elif command == "tick":
        card_id = args.get("card") if args.get("card") in cards else opened
        key = str(args.get("subtask") or args.get("id", "")).removeprefix("details.sub.")
        if card_id not in cards or key not in cards[card_id].get("subtasks", {}):
            raise Refused(f"no subtask {key}")
        cards[card_id]["subtasks"][key]["done"] = bool(args.get("checked", True))
        put(card_id)
    else:
        raise Refused(f"the board has no command {command}")


def answer(line):
    if "call" in line:
        try:
            run(line["command"], line.get("args") or {})
            draw()
            say({"done": line["call"], "outcome": "ok"})
        except Refused as why:
            draw()
            say({"done": line["call"], "outcome": "refused", "reason": str(why)})
    elif "refused" in line:
        print(f"attn refused: {line['refused']}", file=sys.stderr, flush=True)


def main():
    global cards
    say({"hello": 1})
    say({"get": ["cards"]})
    lines = (json.loads(raw) for raw in sys.stdin)
    early = []
    for line in lines:
        if "got" in line:
            cards = line.get("value") or {}
            break
        early.append(line)
    draw()
    for line in itertools.chain(early, lines):
        answer(line)


if __name__ == "__main__":
    main()
