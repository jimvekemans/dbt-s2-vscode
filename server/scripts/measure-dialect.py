#!/usr/bin/env python3
"""Measures the dialect corpus on the scratch database and writes the verdicts into it.

Usage: python3 -I server/scripts/measure-dialect.py [family ...]
       python3 -I server/scripts/measure-dialect.py --self-check
  family        a file name under server/fixtures/dialect without `.sql` (default: every family)
  --self-check  checks, without an engine, that what may never be sent is refused

Each family starts from an empty scratch database and leaves it empty, also when the run
stops on the way. Its entries are sent in file order, one statement per verdict:
  http           through the engine's HTTP API, which receives the text exactly as written;
                 its connections are pooled, so a session setting may outlive one request
  session <name> the entries of one session together, through the container's own client,
                 each followed by a marker query that proves the client reached the engine
A `denied` statement, or one refused with 1149 while a routine body was compiled, is sent
again with `) (` after it: when that twin is not refused as syntax, the engine stopped before
reading the rest, and the verdict becomes `unread`.

Never sent, whatever an entry's verdict says: a statement holding a word of NEVER_SENT, a
path with `..`, or a source other than the two allowed (an `fs` or `kafka` that plain spaces
and line ends do not join to a string with the allowed start, or to `into`: no comment, no
prefix, no other character between); on the client road, also a line the client takes as a
command of its own. The run stops with the entry's id. An answer this
script does not understand also stops the run; it never becomes a verdict.

Sending goes only through server/scripts/dialect-warehouse.sh. Run again at any time: it
rewrites the verdicts and the header of each family it measures.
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
VERDICTS = ("ran", "denied", "unread", "refused", "syntax", "unsupported", "documented", "?")
DENIED = {1044, 1045, 1142, 1143, 1227, 1370, 1410, 1211}
UNSUPPORTED = {1235, 1706}
LEGEND = """\
-- Format: `--@ <id> | <verdict> | <road> | <detail>`, then the statement, up to the next `--@`.
-- Verdicts: ran; denied (for rights, after reading it); unread (denied, or refused while a
-- routine body was compiled, before the engine read all of it: its twin with `) (` added is
-- not refused as syntax); refused (after reading it); syntax
-- (refused as syntax); unsupported (refused as not supported); documented (never sent: the
-- detail gives the documentation and the reason). The detail of a refusal is the engine's
-- code and message. Roads: http (the engine's HTTP API, text as written; its connections are
-- pooled); session <name> (the entries of one session together, through the container's own
-- client); none.
-- Written by server/scripts/measure-dialect.py; the verdicts are not edited by hand."""

# Never sent: a statement holding one of these words, in any case and any quoting, also in a
# comment or a string. They name a file, a place outside the container, or code from outside.
NEVER_SENT = {
    "outfile", "dumpfile", "infile", "backup", "restore", "link", "s3", "gcs", "azure", "hdfs",
    "mongodb", "wasm", "remote", "url", "http", "https",
}
# Allowed only in CREATE PIPELINE, and only with a string after them that starts so.
ALLOWED_SOURCES = {"fs": "/tmp/dbt_s2_dialect_none/", "kafka": "127.0.0.1:9/"}
# The container's client takes these, at the start of a line, as commands of its own.
CLIENT_COMMANDS = {
    "?", "charset", "clear", "connect", "delimiter", "edit", "ego", "exit", "go", "help",
    "nopager", "notee", "nowarning", "pager", "print", "prompt", "query_attributes", "quit",
    "rehash", "resetconnection", "source", "ssl_session_data_print", "status", "system", "tee",
    "use", "warnings",
}


def lex_words(text):
    """Every word and every string of the text, comments and quoted names included."""
    words, strings = [], []
    for match in re.finditer(r"'((?:[^'\\]|\\.|'')*)'|\"((?:[^\"\\]|\\.|\"\")*)\"|`([^`]*)`|([A-Za-z0-9_$@]+)", text):
        quoted = match.group(1) if match.group(1) is not None else match.group(2)
        if quoted is not None:
            strings.append(quoted)
            words += [word.lower() for word in re.findall(r"[A-Za-z0-9_$@]+", quoted)]
        elif match.group(3) is not None:
            words += [word.lower() for word in re.findall(r"[A-Za-z0-9_$@]+", match.group(3))]
        else:
            words.append(match.group(4).lower())
    return words, strings


def find_never_sent(text):
    """Why the text may never be sent, or None."""
    words, strings = lex_words(text)
    named = sorted(set(words) & NEVER_SENT)
    if named:
        return f"it holds {', '.join(named)}"
    if any(".." in string for string in strings) or re.search(r"\.\.\s*/|/\s*\.\.", text):
        return "it holds a path with .."
    sources = [word for word in words if word in ALLOWED_SOURCES]
    if sources:
        if not re.match(r"\s*create\s+(or\s+replace\s+)?(aggregator\s+)?pipeline\b", text, re.I):
            return f"{sources[0]} outside CREATE PIPELINE"
        for source in sources:
            for use in re.finditer(rf"(?<![A-Za-z0-9_$@]){source}(?![A-Za-z0-9_$@])", text, re.I):
                rest = text[use.end():]
                if re.match(r"[ \t\r\n]+into\b", rest, re.I):
                    continue
                string = re.match(r"[ \t\r\n]*['\"]", rest)
                if string is None or not rest.startswith(ALLOWED_SOURCES[source], string.end()):
                    return f"a {source} source other than {ALLOWED_SOURCES[source]}"
    return None


def find_client_command(text):
    """A line the container's client would take as its own command, or None."""
    if "\\" in text:
        return "it holds a backslash"
    for line in text.split("\n"):
        first = line.strip().split(maxsplit=1)
        if first and first[0].lower().rstrip(";") in CLIENT_COMMANDS:
            return f"a line starts with {first[0]}"
    return None


SELF_CHECK_NEVER = [
    "select a from s into outfile '/x'",
    "select a from s into/**/outfile '/x'",
    "select a from s into /* c */ outfile '/x'",
    "select a from s into `outfile` '/x'",
    'load data gcs "bucket/x" into table t',
    'load data s3 "bucket/x" into table t',
    "load data link l 'a' into table t",
    "create pipeline p as load data fs '/tmp/dbt_s2_dialect_none/../../etc/*' into table t",
    "create pipeline p as load data fs '/etc/*' into table t",
    "create pipeline p as load data kafka 'broker:9092/t' into table t",
    "load data fs '/tmp/dbt_s2_dialect_none/x' into table t",
    "select a from s into fs '/tmp/dbt_s2_dialect_none/x'",
    "create function w as wasm from s3 'b/w' with wit from s3 'b/x'",
    "create function w as wasm from gcs 'b/w' with wit from gcs 'b/x'",
    "create function w as wasm from link l 'b/w' with wit from link l 'b/x'",
    "create function w as wasm from azure 'b/w' with wit from azure 'b/x'",
    "create external function f(a int) returns int as remote service 'h:1' format json",
    "create database d on gcs 'b/x' config '{}' credentials '{}'",
    "create database d on azure 'b/x' credentials '{}'",
    "create/**/link l as s3 credentials '{}'",
    "backup database d to '/tmp/x'",
    "restore database d from '/tmp/x'",
    "select load_file('/tmp/x/../y')",
    "create pipeline p as load data fs /* c */ '/etc/passwd' into table t",
    "create pipeline p as load data fs -- c\n'/etc/passwd' into table t",
    "create pipeline p as load data kafka /**/ 'evil.example.com:9092/t' into table t",
    "create pipeline p as load data fs'/etc/passwd' into table t",
    "create pipeline p as load data kafka # c\n'evil.example.com:9092/t' into table t",
]
SELF_CHECK_SENT = [
    "select a from s where a = 1 into @v",
    "create pipeline p as load data fs '/tmp/dbt_s2_dialect_none/*.csv' into table t",
    "create pipeline p as load data kafka '127.0.0.1:9/orders' into table t",
    "show links",
    "select 1 -- a comment",
    "create pipeline p as load data fs\n  '/tmp/dbt_s2_dialect_none/*.csv' into table t",
]
SELF_CHECK_CLIENT = [
    "system ls", "\\! ls", "source /tmp/x.sql", "\\. /tmp/x.sql", "tee /tmp/x", "\\T /tmp/x",
    "pager less", "edit", "select 1;\nsystem ls", "use other", "select 1 \\G",
]


def check_answer_readers():
    wrong = []
    http_cases = [
        (200, '{"results":[{"rows":[]}]}', "ok"),
        (200, '{"results":[],"error":{"code":1146,"message":"Table doesn\'t exist"}}', "code"),
        (200, "not json", "unknown"),
        (200, "{}", "unknown"),
        (400, "Error 1064 (42000): You have an error", "code"),
        (401, "Unauthorized", "unknown"),
        (500, "Error 1064 (42000): x", "unknown"),
        (503, "", "unknown"),
    ]
    for status, text, expected in http_cases:
        if expected not in read_http_answer(status, text):
            wrong.append(f"HTTP {status} {text!r} is not read as {expected}")
    entries = [Entry("e1 | ? | session s", ["select 1"]), Entry("e2 | ? | session s", ["selec 1"])]
    spans = [(2, 3), (6, 7)]
    good_out = f"1\n{MARKER}0\n{MARKER}1\n"
    good_err = "ERROR 1064 (42000) at line 7: You have an error\n"
    try:
        answers = read_session_answer(entries, spans, good_out, good_err)
        if "ok" not in answers[0] or answers[1].get("code") != 1064:
            wrong.append(f"a good client answer is misread: {answers}")
    except SystemExit as stop:
        wrong.append(f"a good client answer stops the run: {stop}")
    for stdout, stderr in [("", "Error: No such container: singlestore"),
                           ("", "ERROR 1045 (28000): Access denied for user"),
                           (f"{MARKER}0\n", ""),
                           (good_out, "a line the script does not know\n")]:
        try:
            read_session_answer(entries, spans, stdout, stderr)
            wrong.append(f"a client answer {stdout!r} / {stderr!r} does not stop the run")
        except SystemExit:
            pass
    return wrong


def check_empty_after_a_stop():
    """A run that stops half way still empties the database: with a fake road, no engine."""
    calls = []

    def fake_http_jobs(jobs):
        calls.append(jobs)
        if jobs != ["empty"]:
            raise SystemExit("the road died")
        return [None]

    real = globals()["http_jobs"]
    globals()["http_jobs"] = fake_http_jobs
    try:
        measure("queries", "self-check")
    except SystemExit:
        pass
    finally:
        globals()["http_jobs"] = real
    if not calls or calls[-1] != ["empty"]:
        return ["a run that stops does not empty the database at the end"]
    return []


def self_check():
    wrong = []
    wrong += [f"sent: {text}" for text in SELF_CHECK_NEVER if find_never_sent(text) is None]
    wrong += [f"refused: {text} ({find_never_sent(text)})" for text in SELF_CHECK_SENT
              if find_never_sent(text) is not None]
    wrong += [f"client: {text}" for text in SELF_CHECK_CLIENT if find_client_command(text) is None]
    for family in PREFIXES:
        path = CORPUS / f"{family}.sql"
        if not path.exists():
            continue
        for entry in read_family(path)[1]:
            if entry.verdict == "documented":
                continue
            why = find_never_sent(entry.text)
            if why:
                wrong.append(f"{entry.id} would be sent, but {why}")
            if entry.road.startswith("session ") and find_client_command(entry.text):
                wrong.append(f"{entry.id} goes through the client, but {find_client_command(entry.text)}")
    wrong += check_answer_readers()
    wrong += check_empty_after_a_stop()
    if wrong:
        sys.exit("self-check failed:\n" + "\n".join(wrong))
    print(f"self-check: {len(SELF_CHECK_NEVER)} never sent, {len(SELF_CHECK_SENT)} sent, "
          f"{len(SELF_CHECK_CLIENT)} client commands, the corpus: as expected")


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
    why = find_never_sent(entry.text)
    if why:
        sys.exit(f"{entry.id}: not sent, {why}; mark it documented")
    if entry.road.startswith("session ") and find_client_command(entry.text):
        sys.exit(f"{entry.id}: not sent through the client, {find_client_command(entry.text)}")


def classify(code, message):
    # 1149 also stands for errors found while a routine body is compiled.
    if code == 1064 or (code == 1149 and re.search(r"syntax error|end of input", message, re.I)):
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
    db = os.environ.get("SINGLESTORE_DB", DATABASE)
    login = f'{os.environ["SINGLESTORE_USER"]}:{os.environ["SINGLESTORE_PASS"]}'
    authorization = "Basic " + base64.b64encode(login.encode()).decode()

    def send(sql):
        body = json.dumps({"sql": sql, "database": db}).encode()
        request = urllib.request.Request(
            f"http://{host}:{port}/api/v2/query/rows", data=body,
            headers={"Authorization": authorization, "Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(request, timeout=120) as answer:
                status, text = answer.status, answer.read().decode(errors="replace")
        except urllib.error.HTTPError as error:
            status, text = error.code, error.read().decode(errors="replace").strip()
        except OSError as error:
            return {"unknown": f"no answer: {error}"}
        return read_http_answer(status, text)

    def rows(sql):
        answer = send(sql)
        if "ok" not in answer:
            raise SystemExit(f"emptying the database failed on {sql!r}: {answer}")
        return answer["ok"]["results"][0]["rows"]

    def empty():
        names = rows(
            "select table_name as n, table_type as k from information_schema.tables "
            f"where table_schema = '{db}'")
        for row in sorted(names, key=lambda row: row["k"] != "VIEW"):
            kind = "view" if row["k"] == "VIEW" else "table"
            rows(f"drop {kind} if exists `{row['n']}`")
        for row in rows(
                "select routine_name as n, routine_type as k from information_schema.routines "
                f"where routine_schema = '{db}'"):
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
            if "unknown" in results[-1]:
                break
    json.dump(results, sys.stdout)


def read_http_answer(status, text):
    """An HTTP 200 may carry an error object; anything not understood is `unknown`."""
    if status == 200:
        try:
            body = json.loads(text)
        except ValueError:
            return {"unknown": f"HTTP 200 without JSON: {text[:200]!r}"}
        error = body.get("error") if isinstance(body, dict) else None
        if isinstance(error, dict) and isinstance(error.get("code"), int):
            return {"code": error["code"], "message": str(error.get("message", ""))}
        if error is None and isinstance(body, dict) and isinstance(body.get("results"), list):
            return {"ok": body}
        return {"unknown": f"HTTP 200 with {text[:200]!r}"}
    found = re.match(r"Error (\d+)(?: \([0-9A-Z]+\))?: (.*)", text, re.DOTALL)
    if status == 400 and found:
        return {"code": int(found.group(1)), "message": found.group(2)}
    return {"unknown": f"HTTP {status}: {text[:200]!r}"}


def http_jobs(jobs):
    done = subprocess.run(
        [str(WAREHOUSE), "run", "--", sys.executable, "-I", str(Path(__file__).resolve()), "--worker"],
        input=json.dumps(jobs), capture_output=True, text=True)
    if done.returncode != 0:
        sys.exit(f"sending through HTTP failed:\n{done.stderr.strip()}")
    try:
        return json.loads(done.stdout)
    except ValueError:
        sys.exit(f"the HTTP worker gave no answer:\n{done.stdout[:500]}\n{done.stderr[:500]}")


# --- the client road: one session, through the container's own client ---------------------

MARKER = "l7_dialect_marker_"


def send_session(entries):
    """One client session; after each entry a marker query, which must come back."""
    delimiter = "//"
    lines, spans = [f"delimiter {delimiter}"], []
    for number, entry in enumerate(entries):
        if delimiter in entry.text:
            sys.exit(f"{entry.id}: holds {delimiter}, which ends a statement on the client road")
        first = len(lines) + 1
        lines += entry.text.split("\n") + [delimiter]
        spans.append((first, len(lines)))
        lines += [f"select '{MARKER}{number}'", delimiter]
    done = subprocess.run(
        [str(WAREHOUSE), "sql", "--force", "--comments", "--batch", "--skip-column-names"],
        input="\n".join(lines) + "\n", capture_output=True, text=True)
    if "sending is paused" in done.stderr or "not up yet" in done.stderr:
        sys.exit(done.stderr.strip())
    return read_session_answer(entries, spans, done.stdout, done.stderr)


def read_session_answer(entries, spans, stdout, stderr):
    """Every marker must come back in order; every error line must belong to an entry."""
    done = subprocess.CompletedProcess([], 0, stdout, stderr)
    markers = re.findall(rf"^{MARKER}(\d+)$", done.stdout, re.MULTILINE)
    if markers != [str(number) for number in range(len(entries))]:
        sys.exit(f"{entries[0].id}: the client road did not reach the engine for every entry\n"
                 f"{done.stdout[-500:]}\n{done.stderr[-500:]}")
    errors = {}
    for line in done.stderr.splitlines():
        if not line.strip():
            continue
        found = re.match(r"ERROR (\d+) \([0-9A-Z]+\) at line (\d+): (.*)$", line)
        if not found:
            sys.exit(f"{entries[0].id}: an answer of the client road is not understood: {line}")
        errors[int(found.group(2))] = (int(found.group(1)), found.group(3))
    results = []
    for (first, last), entry in zip(spans, entries):
        hit = [errors.pop(line) for line in range(first, last + 1) if line in errors]
        results.append({"code": hit[0][0], "message": hit[0][1]} if hit else {"ok": None})
    if errors:
        sys.exit(f"{entries[0].id}: an error of the client road belongs to no entry: {errors}")
    return results


def apply(entry, answer):
    if "unknown" in answer:
        sys.exit(f"{entry.id}: the answer is not understood, so it is no verdict: {answer['unknown']}")
    if "ok" in answer:
        entry.verdict, entry.detail = "ran", ""
    else:
        entry.verdict = classify(answer["code"], answer["message"])
        entry.detail = f"{answer['code']} {one_line(answer['message'])}"
    if entry.verdict == "ran" and re.search(r"\bcreate\s+(or\s+replace\s+)?pipeline\b", entry.text, re.I):
        sys.exit(f"{entry.id}: a pipeline was created; stop sending pipelines and tell the user")


def send_twins(group):
    """A denied entry, or one refused while a routine body was compiled (1149), whose twin
    with `) (` added is refused the same way was not read to its end."""
    denied = [entry for entry in group
              if entry.verdict == "denied" or (entry.verdict == "refused" and entry.detail.startswith("1149 "))]
    if not denied:
        return
    for entry, answer in zip(denied, http_jobs([entry.text + "\n) (" for entry in denied])):
        if "unknown" in answer:
            sys.exit(f"{entry.id}: the answer to its twin is not understood: {answer['unknown']}")
        if "ok" in answer:
            sys.exit(f"{entry.id}: its malformed twin ran")
        if classify(answer["code"], answer["message"]) != "syntax":
            entry.verdict = "unread"
            entry.detail += f" / its twin with ) ( added: {answer['code']} {one_line(answer['message'])}"


def measure(family, version):
    path = CORPUS / f"{family}.sql"
    title, entries = read_family(path)
    number_entries(PREFIXES[family], entries)
    for entry in entries:
        if entry.verdict != "documented":
            check_safe(entry)
    http_jobs(["empty"])
    try:
        send_family(entries)
    finally:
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


def send_family(entries):
    at = 0
    while at < len(entries):
        entry = entries[at]
        if entry.verdict == "documented":
            entry.road = "none"
            at += 1
            continue
        if entry.road.startswith("session "):
            group = [entry]
            while at + len(group) < len(entries) and entries[at + len(group)].road == entry.road:
                group.append(entries[at + len(group)])
            answers = send_session(group)
        else:
            group = []
            while (at + len(group) < len(entries)
                   and entries[at + len(group)].verdict != "documented"
                   and not entries[at + len(group)].road.startswith("session ")):
                group.append(entries[at + len(group)])
            answers = http_jobs([member.text for member in group])
            for member in group:
                member.road = "http"
        if len(answers) != len(group):
            unknown = answers[-1].get("unknown", "") if answers else "no answer"
            sys.exit(f"{group[min(len(answers), len(group)) - 1].id}: the answer is not understood: {unknown}")
        for member, answer in zip(group, answers):
            apply(member, answer)
        send_twins(group)
        at += len(group)


def main():
    if sys.argv[1:] == ["--worker"]:
        worker()
        return
    if sys.argv[1:] == ["--self-check"]:
        self_check()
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
