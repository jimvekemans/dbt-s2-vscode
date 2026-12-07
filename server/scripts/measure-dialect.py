#!/usr/bin/env python3
"""Measures the dialect corpus on the scratch database and writes the verdicts into it.

Usage: python3 -I server/scripts/measure-dialect.py [family ...]
  family   a file name under server/fixtures/dialect without `.sql` (default: every family)

Each family starts from an empty scratch database and leaves it empty. Its entries are sent
in file order, one statement per verdict:
  http           through the engine's HTTP API, which receives the text exactly as written
  session <name> the entries of one session together, through the container's own client
Entries marked `documented` are never sent. Sending goes only through
server/scripts/dialect-warehouse.sh; this script stops before sending anything that names a
file or a place outside the container.

Run again at any time: it rewrites the verdicts and the header of each family it measures.
Standard library only; run it with `python3 -I`.
"""

import base64
import datetime
import json
import os
import re
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path

SERVER = Path(__file__).resolve().parent.parent
CORPUS = SERVER / "fixtures" / "dialect"
WAREHOUSE = SERVER / "scripts" / "dialect-warehouse.sh"
DATABASE = "dbt_s2_dialect"
PREFIXES = {
    "queries": "query",
    "dml": "dml",
    "tables": "table",
    "routines": "routine",
    "pipelines": "pipeline",
    "session": "session",
    "show": "show",
}
VERDICTS = ("ran", "denied", "refused", "syntax", "unsupported", "documented", "?")
DENIED = {1044, 1045, 1142, 1143, 1227, 1370, 1410, 1211}
SYNTAX = {1064, 1149}
UNSUPPORTED = {1235, 1706}
LEGEND = """\
-- Format: `--@ <id> | <verdict> | <road> | <detail>`, then the statement, up to the next `--@`.
-- Verdicts: ran; denied (for rights, after reading it); refused (after reading it); syntax
-- (refused as syntax); unsupported (refused as not supported); documented (not sent: the
-- detail gives the documentation and the reason). The detail of a refusal is the engine's
-- code and message. Roads: http (the engine's HTTP API, text as written); session <name>
-- (the entries of one session together, through the container's own client); none.
-- Written by server/scripts/measure-dialect.py; the verdicts are not edited by hand."""

# Never sent, whatever an entry's verdict says: these name a file or a place outside.
FORBIDDEN = [
    r"\binto\s+(outfile|dumpfile|s3|gcs|kafka|fs|azure|hdfs|link)\b",
    r"\binfile\b",
    r"\bbackup\b",
    r"\brestore\b",
    r"\bcreate\s+(or\s+replace\s+)?link\b",
    r"\b(from|using)\s+(url|http)",
    r"\bon\s+s3\b",
    r"https?://",
]
# A pipeline or load may name only a source that cannot exist or cannot answer.
SOURCE = re.compile(r"\bload\s+data\s+(\w+)\s+'([^']*)'", re.IGNORECASE)
ALLOWED_SOURCES = [("fs", "/tmp/dbt_s2_dialect_none/"), ("kafka", "127.0.0.1:9/")]


class Entry:
    def __init__(self, header, lines):
        fields = [field.strip() for field in header.split("|")]
        self.id = fields[0]
        self.verdict = fields[1] if len(fields) > 1 else "?"
        self.road = fields[2] if len(fields) > 2 else "http"
        self.detail = " | ".join(fields[3:])
        while lines and not lines[0].strip():
            lines.pop(0)
        while lines and not lines[-1].strip():
            lines.pop()
        self.text = "\n".join(lines)
        if self.verdict not in VERDICTS:
            sys.exit(f"{self.id}: unknown verdict {self.verdict!r}")

    def header(self):
        fields = [self.id, self.verdict, self.road]
        if self.detail:
            fields.append(self.detail)
        return "--@ " + " | ".join(fields)


def read_family(path):
    title, entries, header, lines = None, [], None, []
    for line in path.read_text().split("\n"):
        if line.startswith("--@ "):
            if header is not None:
                entries.append(Entry(header, lines))
            header, lines = line[4:], []
        elif header is None:
            if title is None and line.startswith("-- Dialect corpus:"):
                title = line
        else:
            lines.append(line)
    if header is not None:
        entries.append(Entry(header, lines))
    return title or f"-- Dialect corpus: {path.stem}.", entries


def number_entries(prefix, entries):
    used = {entry.id for entry in entries}
    taken = [int(entry.id.rsplit("-", 1)[1]) for entry in entries
             if re.fullmatch(rf"{prefix}-\d+", entry.id)]
    next_number = max(taken, default=0) + 1
    for entry in entries:
        if entry.id == "#":
            while f"{prefix}-{next_number:03}" in used:
                next_number += 1
            entry.id = f"{prefix}-{next_number:03}"
            used.add(entry.id)
            next_number += 1
    ids = [entry.id for entry in entries]
    if len(ids) != len(set(ids)):
        sys.exit(f"{prefix}: an id is used twice")


def write_family(path, title, measured, entries):
    parts = [title, "--", f"-- Measured: {measured}", LEGEND, ""]
    for entry in entries:
        parts += [entry.header(), entry.text, ""]
    path.write_text("\n".join(parts))


def check_safe(entry):
    text = entry.text.lower()
    for pattern in FORBIDDEN:
        if re.search(pattern, text):
            sys.exit(f"{entry.id}: names a file or a place outside; mark it documented")
    for kind, place in SOURCE.findall(text):
        if not any(kind == allowed and place.startswith(prefix) for allowed, prefix in ALLOWED_SOURCES):
            sys.exit(f"{entry.id}: source {kind} '{place}' may not be sent; mark it documented")


def classify(code, message):
    if code in SYNTAX:
        return "syntax"
    if code in DENIED or "denied" in message.lower():
        return "denied"
    if code in UNSUPPORTED or "not supported" in message.lower():
        return "unsupported"
    return "refused"


def one_line(message):
    return " ".join(message.replace("|", "/").split())


# --- the worker: runs under `dialect-warehouse.sh run`, sends through the HTTP API ---------

def worker():
    jobs = json.load(sys.stdin)
    host, port = os.environ["SINGLESTORE_HOST"], os.environ["SINGLESTORE_HTTP_PORT"]
    login = f'{os.environ["SINGLESTORE_USER"]}:{os.environ["SINGLESTORE_PASS"]}'
    authorization = "Basic " + base64.b64encode(login.encode()).decode()

    def send(sql):
        body = json.dumps({"sql": sql, "database": os.environ["SINGLESTORE_DB"]}).encode()
        request = urllib.request.Request(
            f"http://{host}:{port}/api/v2/query/rows", data=body,
            headers={"Authorization": authorization, "Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(request, timeout=120) as answer:
                return {"ok": json.loads(answer.read().decode())}
        except urllib.error.HTTPError as error:
            text = error.read().decode(errors="replace").strip()
            found = re.match(r"Error (\d+)(?: \([0-9A-Z]+\))?: (.*)", text, re.DOTALL)
            if found:
                return {"code": int(found.group(1)), "message": found.group(2)}
            return {"code": 0, "message": f"HTTP {error.code}: {text}"}

    def rows(sql):
        answer = send(sql)
        if "ok" not in answer:
            raise SystemExit(f"emptying the database failed on {sql!r}: {answer}")
        return answer["ok"]["results"][0]["rows"]

    def empty():
        names = rows(
            "select table_name as n, table_type as k from information_schema.tables "
            f"where table_schema = '{DATABASE}'")
        for row in sorted(names, key=lambda row: row["k"] != "VIEW"):
            kind = "view" if row["k"] == "VIEW" else "table"
            rows(f"drop {kind} if exists `{row['n']}`")
        for row in rows(
                "select routine_name as n, routine_type as k from information_schema.routines "
                f"where routine_schema = '{DATABASE}'"):
            rows(f"drop {row['k'].lower()} if exists `{row['n']}`")
        for row in rows("show aggregates"):
            rows(f"drop aggregate if exists `{list(row.values())[0]}`")

    results = []
    for job in jobs:
        if job == "empty":
            empty()
            results.append(None)
        elif job == "version":
            results.append(rows("select @@memsql_version as v")[0]["v"])
        else:
            results.append(send(job))
    json.dump(results, sys.stdout)


def http_jobs(jobs):
    done = subprocess.run(
        [str(WAREHOUSE), "run", "--", sys.executable, "-I", str(Path(__file__).resolve()), "--worker"],
        input=json.dumps(jobs), capture_output=True, text=True)
    if done.returncode != 0:
        sys.exit(f"sending through HTTP failed:\n{done.stderr.strip()}")
    return json.loads(done.stdout)


# --- the client road: one session, through the container's own client ---------------------

def send_session(entries):
    delimiter = "//"
    lines, spans = [f"delimiter {delimiter}"], []
    for entry in entries:
        if delimiter in entry.text:
            sys.exit(f"{entry.id}: holds {delimiter}, which ends a statement on the client road")
        first = len(lines) + 1
        lines += entry.text.split("\n")
        lines[-1] += delimiter
        spans.append((first, len(lines)))
    done = subprocess.run(
        [str(WAREHOUSE), "sql", "--force", "--comments", "--batch"],
        input="\n".join(lines) + "\n", capture_output=True, text=True)
    if "sending is paused" in done.stderr or "not up yet" in done.stderr:
        sys.exit(done.stderr.strip())
    errors = {}
    for found in re.finditer(r"^ERROR (\d+) \([0-9A-Z]+\) at line (\d+): (.*)$", done.stderr, re.MULTILINE):
        errors[int(found.group(2))] = (int(found.group(1)), found.group(3))
    results = []
    for first, last in spans:
        hit = [errors[line] for line in range(first, last + 1) if line in errors]
        results.append({"code": hit[0][0], "message": hit[0][1]} if hit else {"ok": None})
    return results


def apply(entry, answer):
    if "ok" in answer:
        entry.verdict, entry.detail = "ran", ""
    else:
        entry.verdict = classify(answer["code"], answer["message"])
        entry.detail = f"{answer['code']} {one_line(answer['message'])}"
    if entry.verdict == "ran" and re.search(r"\bcreate\s+(or\s+replace\s+)?pipeline\b", entry.text, re.I):
        sys.exit(f"{entry.id}: a pipeline was created; stop sending pipelines and tell the user")


def measure(family, version):
    path = CORPUS / f"{family}.sql"
    title, entries = read_family(path)
    number_entries(PREFIXES[family], entries)
    for entry in entries:
        if entry.verdict != "documented":
            check_safe(entry)
    http_jobs(["empty"])
    at = 0
    while at < len(entries):
        entry = entries[at]
        if entry.verdict == "documented":
            entry.road = "none"
            at += 1
        elif entry.road.startswith("session "):
            group = [entry]
            while at + len(group) < len(entries) and entries[at + len(group)].road == entry.road:
                group.append(entries[at + len(group)])
            for member, answer in zip(group, send_session(group)):
                apply(member, answer)
            at += len(group)
        else:
            group = []
            while (at + len(group) < len(entries)
                   and entries[at + len(group)].verdict != "documented"
                   and not entries[at + len(group)].road.startswith("session ")):
                group.append(entries[at + len(group)])
            for member, answer in zip(group, http_jobs([member.text for member in group])):
                member.road = "http"
                apply(member, answer)
            at += len(group)
    http_jobs(["empty"])
    today = datetime.date.today().isoformat()
    measured = (f"SingleStore {version} (the local container), {today}, as user {DATABASE}, which may "
                f"change rows,\n-- tables, views, procedures and functions of database {DATABASE} "
                "and nothing else")
    write_family(path, title, measured, entries)
    counts = {}
    for entry in entries:
        counts[entry.verdict] = counts.get(entry.verdict, 0) + 1
    print(f"{family}: {len(entries)} entries, " + ", ".join(f"{k} {v}" for k, v in sorted(counts.items())))


def main():
    if sys.argv[1:] == ["--worker"]:
        worker()
        return
    families = sys.argv[1:] or [name for name in PREFIXES if (CORPUS / f"{name}.sql").exists()]
    for family in families:
        if family not in PREFIXES:
            sys.exit(f"unknown family {family!r}")
    version = http_jobs(["version"])[0]
    for family in families:
        measure(family, version)


if __name__ == "__main__":
    main()
