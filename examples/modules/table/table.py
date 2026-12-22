"""The Table module's program: it answers ranges of the rows of a CSV or TSV file. It keeps where every
200th record starts in the file, not the records."""

import csv
import itertools
import json
import os
import sys

csv.field_size_limit(sys.maxsize)

STEP = 200
# 120 bytes fill the viewer's widest column, of 320 points. The cut bounds what a page of rows takes.
CELL = 120

tables = {}


class Refused(Exception):
    pass


def say(line):
    print(json.dumps(line), flush=True)


class Table:
    def __init__(self, path, file, version):
        self.version = version
        self.dialect = "excel-tab" if path.lower().endswith(".tsv") else "excel"
        self.starts, self.count, self.longest = [], 0, []
        self.at = 0
        for start, record in self.records(file, 0):
            if self.count % STEP == 0:
                self.starts.append(start)
            self.count += 1
            self.longest += [0] * (len(record) - len(self.longest))
            for column, cell in enumerate(record):
                if len(cell) > self.longest[column]:
                    self.longest[column] = len(cell)

    def lines(self, file):
        for line in file:
            self.at += len(line)
            yield line.decode("utf-8-sig" if self.at == len(line) else "utf-8", "replace")

    def records(self, file, start):
        file.seek(start)
        self.at = start
        reader = csv.reader(self.lines(file), self.dialect)
        while True:
            start = self.at
            record = next(reader, None)
            if record is None:
                return
            if record:
                yield start, record

    def read(self, file, first, last, columns):
        if first >= min(last + 1, self.count):
            return []
        found = self.records(file, self.starts[first // STEP])
        return [self.shown(record, columns) for _, record in itertools.islice(found, first % STEP, last + 1 - first // STEP * STEP)]

    def shown(self, record, columns):
        cells = [cell[:CELL].replace("\r\n", "↵").replace("\n", "↵") for cell in record[columns]]
        cells = [cell.encode()[:CELL].decode(errors="ignore") for cell in cells]
        return cells + [""] * (len(self.longest[columns]) - len(cells))


def rows(path, first, last, left=1, right=None, version=None):
    name = os.path.basename(path)
    try:
        with open(path, "rb") as file:
            stat = os.fstat(file.fileno())
            now = f"{stat.st_ino}-{stat.st_size}-{stat.st_mtime_ns}"
            if now == version:
                return {"version": now}
            if path not in tables or tables[path].version != now:
                tables[path] = Table(path, file, now)
            table = tables[path]
            columns = slice(max(left, 1) - 1, right)
            header = table.read(file, 0, 0, columns)
            return {"version": now, "count": max(table.count - 1, 0), "columns": len(table.longest),
                    "header": header[0] if header else [], "longest": table.longest[columns],
                    "rows": table.read(file, max(first, 1), last, columns)}
    except FileNotFoundError:
        raise Refused(f"{name} is gone.")
    except PermissionError:
        raise Refused(f"attn may not read {name}.")
    except (OSError, csv.Error) as why:
        raise Refused(f"attn cannot read {name} as a table: {why}.")


def main():
    for line in map(json.loads, sys.stdin):
        if "run" in line:
            try:
                subject = line.get("tile", {}).get("subject")
                if not subject:
                    raise Refused("Open a .csv or .tsv file, then call the tile that shows it.")
                result = rows(subject["path"], **line["args"])
                say({"run": line["run"], "outcome": "ok", "result": result})
            except Refused as why:
                say({"run": line["run"], "outcome": "refused", "reason": str(why)})


if __name__ == "__main__":
    main()
