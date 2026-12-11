#!/usr/bin/env python3
"""Writes a synthetic dbt project for SingleStore, for scale and performance checks that need
more models than any fixture has. Standard library only. The same size and seed give the same
files, byte for byte, on any machine and any Python 3 (the random numbers come from a generator
written out below, not from `random`).

    scripts/gen-project.py <n-models> <dir> [--seed N] [--documented FRACTION]

The project is layered the way a large dbt project is. Source tables (one system per business
domain and market) are cleaned up by staging models, one per table. Intermediate models join,
aggregate, rank, pivot and union them. Marts serve the result. Models read each other with ref()
and the raw tables with source(), use CTEs, joins, aggregates, window functions, subqueries, a
handful of macros, seeds, config() blocks (also in YAML), incremental and ephemeral models,
var() and target. Every column the SQL names exists: the generator tracks the output columns of
every model it writes, so a clean trace of the whole project is the expected result:

    dbt-s2 corpus --project <dir>
    E2E_CORPUS=<dir> scripts/e2e.sh corpus       (the editor on it, cold and warm start)

`dir` is created if it is missing. A directory that a previous run filled (it holds .gen-project)
is replaced; any other directory that is not empty is refused. The credentials in profiles.yml
come from SINGLESTORE_HOST, SINGLESTORE_USER, SINGLESTORE_PASS, SINGLESTORE_DB and
SINGLESTORE_PORT (default 3306), as in server/fixtures/live_shop. No warehouse is needed to trace.

--documented sets the share of models whose columns the YAML lists (default: 0.60 of the staging
models, 0.25 of the intermediate ones, 0.65 of the marts). The generator knows the true columns
of every model, so `dbt-s2 corpus` reports on the documented ones: "Documented columns inferred"
below 100% means the tracer and the generator disagree.
"""
from __future__ import annotations

import argparse
import re
import shutil
import sys
from dataclasses import dataclass, field
from pathlib import Path
from typing import Dict, List, Optional, Sequence, Tuple

GENERATOR_FORMAT = 1  # bumped when the same size and seed would write different files
PROJECT = "synthetic"
MARKER = ".gen-project"
OWNED = ("models", "macros", "seeds", "dbt_project.yml", "profiles.yml", ".gitignore", "README.md", MARKER)
SHARES = (0.30, 0.40)  # of the models: staging, intermediate; the marts are the rest
DOCUMENTED = {"staging": 0.60, "intermediate": 0.25, "marts": 0.65}
MAX_DEPTH = 10  # longest chain of models a model may read from
MAX_WIDTH = 40  # widest model another model may read from
MAX_UNION = 16  # most branches of a union of markets
MAX_NAME = 56  # longest model name

# Words SingleStore 10.10 refuses as a column name or an alias, measured in
# server/crates/s2-functions/data/reserved-words.json. Nothing generated may be one.
RESERVED = frozenset(
    """
    add all alter analyze and as asc asensitive before between bigint binary blob both by call
    cascade case change char character check collate column condition constraint continue convert
    create cross cursor database databases dec decimal declare default delayed delete desc describe
    deterministic distinct distinctrow div double drop each else elseif enclosed escaped except
    exists exit explain fetch float float4 float8 for force foreign from full fulltext grant group
    having high_priority if ignore in index infile inner inout insensitive insert int int2 int4 int8
    integer intersect interval into is iterate join key keys kill lateral leading left like limit
    lines load lock long longblob longtext loop low_priority match maxvalue mediumblob mediumint
    mediumtext minus mod modifies natural not no_write_to_binlog numeric on optimize option
    optionally or order out outer over precision primary procedure purge range read reads real
    references regexp release remote rename replace require restrict return returning revoke right
    rlike schema schemas select sensitive separator set show smallint spatial specific sql
    sqlexception sqlstate sqlwarning sql_big_result sql_buffer_result sql_calc_found_rows
    sql_no_cache sql_small_result starting straight_join table terminated then tinyblob tinyint
    tinytext to trailing trigger unbounded undo union unique unlock unsigned update usage use using
    values varbinary varchar varying when where while window with within write xor zerofill
    """.split()
)


class GeneratorError(Exception):
    """A bug of the generator, found by its own checks before anything is written."""


# ---------------------------------------------------------------------------------------------
# Random numbers
# ---------------------------------------------------------------------------------------------


class Rng:
    """SplitMix64: a few lines, and the same numbers on every platform and Python version."""

    MASK = (1 << 64) - 1

    def __init__(self, seed: int):
        self.state = seed & self.MASK

    def next(self) -> int:
        self.state = (self.state + 0x9E3779B97F4A7C15) & self.MASK
        z = self.state
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & self.MASK
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & self.MASK
        return z ^ (z >> 31)

    def below(self, n: int) -> int:
        return self.next() % n

    def between(self, low: int, high: int) -> int:
        return low + self.below(high - low + 1)

    def chance(self, p: float) -> bool:
        return (self.next() >> 11) < p * (1 << 53)

    def pick(self, items: Sequence):
        return items[self.below(len(items))]

    def sample(self, items: Sequence, k: int) -> list:
        pool = list(items)
        return [pool.pop(self.below(len(pool))) for _ in range(min(k, len(pool)))]

    def shuffle(self, items: list) -> None:
        for i in range(len(items) - 1, 0, -1):
            j = self.below(i + 1)
            items[i], items[j] = items[j], items[i]

    def weighted(self, pairs: Sequence[Tuple[object, int]]):
        point = self.below(sum(weight for _, weight in pairs))
        for value, weight in pairs:
            if point < weight:
                return value
            point -= weight
        raise AssertionError("unreachable")


# ---------------------------------------------------------------------------------------------
# Vocabulary
# ---------------------------------------------------------------------------------------------

# Business domains and the things each one keeps tables of. A domain becomes a source system
# per market ("shop_be", "shop_nl", ...) once the project has more tables than entities.
DOMAINS: Dict[str, List[str]] = {
    "shop": ["customer", "order", "order_item", "product", "category", "cart", "cart_item", "review", "promotion", "wishlist"],
    "billing": ["invoice", "invoice_line", "payment", "refund", "subscription", "plan", "coupon", "credit_note", "tax_rate", "payment_method"],
    "crm": ["account", "contact", "lead", "opportunity", "activity", "note", "task", "campaign_member", "segment", "territory"],
    "support": ["ticket", "ticket_comment", "agent", "queue", "sla_policy", "survey_response", "tag", "escalation", "canned_reply"],
    "logistics": ["shipment", "parcel", "carrier", "route", "stop", "delivery_attempt", "depot", "vehicle", "driver", "return_request"],
    "inventory": ["stock_level", "stock_move", "supplier", "purchase_order", "purchase_order_line", "warehouse", "batch", "stocktake", "reorder_rule", "measure_unit"],
    "marketing": ["campaign", "channel", "ad_group", "ad_spend", "email_send", "email_event", "audience", "creative", "lead_source", "utm_session"],
    "web": ["session", "pageview", "event", "device", "visitor", "experiment", "variant", "conversion", "consent"],
    "hr": ["employee", "department", "position", "timesheet", "leave_request", "contract", "payslip", "training", "office", "review_cycle"],
    "finance": ["ledger_account", "journal_entry", "journal_line", "budget", "cost_center", "vendor", "vendor_invoice", "bank_transaction", "fx_rate", "fiscal_period"],
    "product": ["feature", "build", "usage_event", "license", "workspace", "api_token", "plan_limit", "feedback", "incident", "deployment"],
    "risk": ["alert", "risk_case", "rule", "decision", "watchlist_entry", "screening", "assessment", "control"],
}
ALL_ENTITIES = frozenset(e for entities in DOMAINS.values() for e in entities)
# Entities of other domains that the tables of a domain refer to: the hubs of the join graph.
REFERS_TO = {
    "shop": ["customer", "product", "campaign", "employee"],
    "billing": ["customer", "order", "account", "product"],
    "crm": ["customer", "account", "employee", "campaign"],
    "support": ["customer", "order", "product", "employee"],
    "logistics": ["order", "warehouse", "supplier", "customer", "employee"],
    "inventory": ["product", "supplier", "employee", "order"],
    "marketing": ["campaign", "customer", "product", "account"],
    "web": ["customer", "campaign", "product", "account"],
    "hr": ["employee", "account"],
    "finance": ["invoice", "supplier", "employee", "account"],
    "product": ["customer", "account", "employee"],
    "risk": ["customer", "account", "employee", "order", "invoice"],
}
MARKETS = "be nl de fr uk es it pt pl se dk no fi ie at ch cz hu ro gr bg hr sk si lt lv ee lu mt".split()

TEXT_POOL = ["name", "status", "type", "code", "description", "email", "phone", "title", "label", "channel", "segment",
             "category", "source", "notes", "language", "city", "tier", "priority", "country_code", "currency_code"]
TEXT_SUFFIXES = ["name", "status", "type", "code", "number"]
NUM_POOL = ["amount", "quantity", "unit_price", "discount_pct", "tax_amount", "total_amount", "weight_kg", "score",
            "balance", "duration_sec", "cost", "margin", "rate", "volume"]
MONEY = ("amount", "unit_price", "tax_amount", "total_amount", "cost", "balance")  # some tables keep these in cents
DATE_POOL = ["due_date", "start_date", "end_date", "birth_date", "valid_from", "valid_to", "shipped_date"]
TS_POOL = ["deleted_at", "confirmed_at", "closed_at", "occurred_at", "published_at", "last_seen_at"]
FLAG_POOL = ["is_active", "is_deleted", "is_test", "is_primary", "is_verified", "is_billable"]
JSON_POOL = ["payload", "properties", "metadata"]
JSON_KEYS = ["device", "channel", "browser", "locale", "version", "campaign"]
# Names that mean something only with the entity in front once they come from a joined model.
COMMON = frozenset(["name", "status", "type", "code", "description", "notes", "title", "label", "created_at", "updated_at",
                    "amount", "quantity", "loaded_at", "created_date", "source", "category", "segment", "channel"])
# The values a pivot makes a column of, by the word a text column ends with.
PIVOT_VALUES = {
    "status": ["new", "active", "closed", "cancelled"],
    "type": ["standard", "premium", "trial"],
    "channel": ["web", "store", "phone", "partner"],
    "segment": ["consumer", "business", "public"],
    "tier": ["bronze", "silver", "gold"],
    "priority": ["low", "normal", "high"],
    "source": ["organic", "paid", "referral"],
}
STEP_NAMES = ["cleaned", "typed", "enriched", "flagged", "bucketed", "scored", "filtered", "reshaped", "adjusted", "checked"]
QUALIFIERS = ["active", "recent", "daily", "weekly", "summary", "latest", "clean", "scored", "core", "extended", "history", "current"]

SQL_TYPES = {"id": "bigint", "text": "varchar(120)", "num": "decimal(18,2)", "date": "date", "ts": "datetime(6)", "flag": "tinyint", "json": "json"}
TYPE_OVERRIDES = {
    "email": "varchar(255)", "description": "text", "notes": "text", "country_code": "char(2)", "currency_code": "char(3)",
    "language": "char(2)", "quantity": "int", "score": "double", "discount_pct": "decimal(5,2)", "duration_sec": "int",
    "status": "varchar(40)", "type": "varchar(40)", "code": "varchar(40)", "tier": "varchar(20)", "priority": "varchar(20)",
    "phone": "varchar(40)",
}

# Small tables that models join to, written as seeds.
SEEDS = {
    "country_codes": (
        [("country_code", "text"), ("country_name", "text"), ("region", "text")],
        [["BE", "Belgium", "emea"], ["NL", "Netherlands", "emea"], ["DE", "Germany", "emea"], ["FR", "France", "emea"],
         ["UK", "United Kingdom", "emea"], ["ES", "Spain", "emea"], ["IT", "Italy", "emea"], ["PL", "Poland", "emea"],
         ["SE", "Sweden", "nordics"], ["DK", "Denmark", "nordics"], ["NO", "Norway", "nordics"], ["US", "United States", "americas"]],
    ),
    "currency_rates": (
        [("currency_code", "text"), ("rate_to_eur", "num"), ("decimals", "num")],
        [["EUR", "1.0000", "2"], ["GBP", "1.1700", "2"], ["USD", "0.9200", "2"], ["SEK", "0.0870", "2"], ["DKK", "0.1340", "2"],
         ["NOK", "0.0860", "2"], ["PLN", "0.2320", "2"], ["CHF", "1.0400", "2"]],
    ),
    "status_labels": (
        [("status", "text"), ("status_label", "text"), ("is_final", "flag")],
        [["new", "New", "0"], ["pending", "Pending", "0"], ["active", "Active", "0"], ["paid", "Paid", "0"],
         ["closed", "Closed", "1"], ["cancelled", "Cancelled", "1"]],
    ),
}

MACROS = {
    "cents_to_units": """\
{#- Money the raw tables keep as whole cents, as a decimal amount. -#}
{% macro cents_to_units(column, scale=2) -%}
round({{ column }} / 100.0, {{ scale }})
{%- endmacro %}
""",
    "safe_divide": """\
{% macro safe_divide(numerator, denominator) -%}
{{ numerator }} / nullif({{ denominator }}, 0)
{%- endmacro %}
""",
    "surrogate_key": """\
{#- One hash over several columns; a missing value counts as an empty string. -#}
{% macro surrogate_key(columns) -%}
md5(concat_ws('|'
{%- for column in columns -%}
, coalesce(cast({{ column }} as char), '')
{%- endfor -%}
))
{%- endmacro %}
""",
    "days_since": """\
{% macro days_since(column) -%}
datediff(now(), {{ column }})
{%- endmacro %}
""",
    "import_refs": """\
{#- The import CTEs of a model: one per model it reads, named like the model. -#}
{% macro import_refs(names) -%}
with
{%- for name in names %}
{{ name }} as (select with (materialize = off) * from {{ ref(name) }}){{ "," if not loop.last }}
{%- endfor %}
{%- endmacro %}
""",
    "star_except": """\
{#- Every column of a relation but the ones named: asks the warehouse for them, or the YAML when offline. -#}
{% macro star_except(relation, except=[]) -%}
{%- set kept = [] -%}
{%- for column in adapter.get_columns_in_relation(relation) -%}
{%- if column.name | lower not in except -%}{%- do kept.append(column.name) -%}{%- endif -%}
{%- endfor -%}
{{ kept | join(', ') }}
{%- endmacro %}
""",
    "sum_by": """\
{#- One sum of `measure` per value of `column`: new_amount, paid_amount, ... -#}
{% macro sum_by(column, values, measure) -%}
{%- for value in values %}
sum(case when {{ column }} = '{{ value }}' then {{ measure }} else 0 end) as {{ value }}_{{ measure }}{{ "," if not loop.last }}
{%- endfor %}
{%- endmacro %}
""",
    "union_all": """\
{#- The same columns of several relations, one after the other, each row tagged with its market. -#}
{% macro union_all(relations, columns, labels) -%}
{%- for relation in relations %}
select
    '{{ labels[loop.index0] }}' as market,
    {%- for column in columns %}
    {{ column }}{{ "," if not loop.last }}
    {%- endfor %}
from {{ relation }}
{%- if not loop.last %}
union all
{%- endif %}
{%- endfor %}
{%- endmacro %}
""",
}


def plural(word: str) -> str:
    head, _, last = word.rpartition("_")
    if last.endswith("y") and len(last) > 1 and last[-2] not in "aeiou":
        last = last[:-1] + "ies"
    elif last.endswith(("s", "x", "ch", "sh")):
        last += "es"
    else:
        last += "s"
    return f"{head}_{last}" if head else last


def market_name(i: int) -> str:
    return MARKETS[i] if i < len(MARKETS) else f"x{i + 1}"


# ---------------------------------------------------------------------------------------------
# What the generator knows about the tables and models it writes
# ---------------------------------------------------------------------------------------------


@dataclass(frozen=True)
class Col:
    name: str
    kind: str  # id, text, num, date, ts, flag, json
    sql_type: str = ""  # of a source column
    calc: bool = False  # a count, sum, window or other calculation: not summed up again

    def __post_init__(self):
        if self.name in RESERVED or not self.name:
            raise GeneratorError(f"column name {self.name!r} is a reserved word")


def sql_type_of(name: str, kind: str) -> str:
    if name.endswith("_cents"):
        return "bigint"
    if name in TYPE_OVERRIDES:
        return TYPE_OVERRIDES[name]
    if kind == "text" and name.rsplit("_", 1)[-1] in ("status", "type", "code", "number"):
        return "varchar(40)"
    return SQL_TYPES[kind]


@dataclass(eq=False)
class Entity:
    """One kind of source table, and how staging cleans it up (the same in every market)."""

    domain: str
    name: str
    pk: str
    cols: List[Col]  # the raw table
    items: List[Tuple[str, Col]]  # the staging select list: expression, output column
    shape: str  # plain, renamed, dedupe, incremental, filtered
    ts: Optional[str]  # the staging column that says when a row changed
    predicate: Optional[str]  # of a filtered staging model
    pii: bool
    out: List[Col] = field(default_factory=list)
    instances: List["Model"] = field(default_factory=list)

    @property
    def plural(self) -> str:
        return plural(self.name)


@dataclass(eq=False)
class SourceTable:
    system: str
    name: str
    entity: Entity
    declared: bool  # the YAML lists the columns


@dataclass(eq=False)
class Model:
    name: str
    layer: str  # staging, intermediate, marts
    domain: str
    entity: str  # singular noun its rows are about
    cols: List[Col]
    pk: Optional[str]
    sql: str
    refs: List[str]
    n_sources: int
    depth: int
    description: str
    config: Dict[str, object]
    config_in_yaml: bool
    documented: bool
    directory: str  # under models/


@dataclass
class Draft:
    """What a recipe makes of the models it picked; `finish` turns it into a Model."""

    sql: str
    cols: List[Col]
    pk: Optional[str]
    entity: str
    domain: str
    refs: List[str]
    depth: int
    descriptor: str  # what the name says: orders_with_customers
    kind: str  # plain, dim, fact, agg
    description: str
    n_sources: int = 0
    incremental: bool = False


def carry(outs: "Names", c: Col, *wanted: str) -> Col:
    """The column of a model, as it comes through another model's select list."""
    return Col(outs.take(*(wanted or (c.name,))), c.kind, "", c.calc)


class Names:
    """Names that must not repeat within one query or one model."""

    def __init__(self):
        self.used = set()

    def take(self, wanted: str, *fallbacks: str) -> str:
        for candidate in (wanted,) + fallbacks:
            if candidate not in self.used and candidate not in RESERVED:
                self.used.add(candidate)
                return candidate
        n = 2
        while f"{wanted}_{n}" in self.used:
            n += 1
        self.used.add(f"{wanted}_{n}")
        return f"{wanted}_{n}"


# ---------------------------------------------------------------------------------------------
# SQL text
# ---------------------------------------------------------------------------------------------


def jinja(expression: str) -> str:
    return "{{ " + expression + " }}"


def ref(name: str) -> str:
    return jinja(f"ref('{name}')")


def source_call(system: str, table: str) -> str:
    return jinja(f"source('{system}', '{table}')")


THIS = jinja("this")
IF_INCREMENTAL = "{% if is_incremental() %}"
ENDIF = "{% endif %}"
SINCE_START = "'" + jinja('var("start_date")') + "'"


def indent(text: str, n: int = 4) -> str:
    pad = " " * n
    return "\n".join(pad + line if line else line for line in text.split("\n"))


def render_item(expression: str, name: str) -> str:
    if expression == name or expression.endswith("." + name):
        return expression
    return f"{expression} as {name}"


def select_block(items: List[Tuple[str, Col]], tail: str) -> str:
    body = ",\n".join("    " + render_item(expression, col.name) for expression, col in items)
    return f"select\n{body}\n{tail}"


def cte(name: str, body: str) -> str:
    return f"{name} as (\n{indent(body)}\n)"


def chain(header: str, ctes: List[str], final: str) -> str:
    """`header` is import CTEs (starting with `with`) or empty; `ctes` more of them."""
    parts = ([header] if header else []) + list(ctes)
    if not parts:
        return final + "\n"
    if not header:
        parts[0] = "with " + parts[0]
    return ",\n\n".join(parts) + "\n\n" + final + "\n"


def sentence(text: str) -> str:
    """snake_case words as the start of a sentence."""
    text = text.replace("_", " ")
    return text[:1].upper() + text[1:]


def strip_ts(name: str) -> str:
    for suffix in ("_at", "_date", "_ts", "_on"):
        if name.endswith(suffix) and len(name) > len(suffix):
            return name[: -len(suffix)]
    return name


def yaml_string(text: str) -> str:
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"') + '"'


def yaml_value(value: object) -> str:
    if isinstance(value, list):
        return "[" + ", ".join(str(v) for v in value) + "]"
    return str(value)


def config_call(config: Dict[str, object]) -> str:
    def literal(value: object) -> str:
        if isinstance(value, list):
            return "[" + ", ".join(literal(v) for v in value) + "]"
        return f"'{value}'"

    return jinja("config(" + ", ".join(f"{key}={literal(value)}" for key, value in config.items()) + ")")


# ---------------------------------------------------------------------------------------------
# The tables of one kind of entity, and their staging models
# ---------------------------------------------------------------------------------------------


def make_entity(rng: Rng, domain: str, name: str) -> Entity:
    pk = name + "_id"
    keys: List[Col] = []
    attrs: List[Col] = []
    stamps: List[Col] = []
    taken = set()

    def add(into: List[Col], col_name: str, kind: str) -> None:
        if col_name in taken or col_name in RESERVED:
            return
        taken.add(col_name)
        into.append(Col(col_name, kind, sql_type_of(col_name, kind)))

    add(keys, pk, "id")
    local = [e + "_id" for e in DOMAINS[domain] if e != name]
    shared = [e + "_id" for e in REFERS_TO[domain] if e != name]
    for _ in range(rng.between(1, 3)):
        add(keys, rng.pick(local) if local and (rng.chance(0.6) or not shared) else rng.pick(shared), "id")
    for _ in range(rng.between(1, 4)):
        add(attrs, f"{name}_{rng.pick(TEXT_SUFFIXES)}" if rng.chance(0.45) else rng.pick(TEXT_POOL), "text")
    for _ in range(rng.between(0, 3)):
        number = rng.pick(NUM_POOL)
        if number + "_cents" in taken:
            continue
        if number in MONEY and rng.chance(0.25):
            if number in taken:
                continue
            number += "_cents"
        add(attrs, number, "num")
    if rng.chance(0.35):
        add(attrs, rng.pick(DATE_POOL), "date")
    for _ in range(rng.between(0, 2)):
        add(attrs, rng.pick(FLAG_POOL), "flag")
    if rng.chance(0.10):
        add(attrs, rng.pick(JSON_POOL), "json")
    rng.shuffle(attrs)
    if rng.chance(0.9):
        add(stamps, "created_at", "ts")
        if rng.chance(0.75):
            add(stamps, "updated_at", "ts")
    if rng.chance(0.2):
        add(stamps, rng.pick(TS_POOL), "ts")
    if rng.chance(0.6):
        add(stamps, "_loaded_at", "ts")
    cols = keys + attrs + stamps
    names = {c.name for c in cols}

    # staging: what each column becomes
    items: List[Tuple[str, Col]] = []
    for c in cols:
        if c.name == "_loaded_at":
            if rng.chance(0.5):
                items.append((c.name, Col("loaded_at", "ts")))
        elif c.kind == "num" and c.name.endswith("_cents"):
            items.append((jinja(f"cents_to_units('{c.name}')"), Col(c.name[: -len("_cents")], "num")))
        elif c.kind == "text":
            word = c.name if c.name in TEXT_POOL else c.name.rsplit("_", 1)[-1]
            expression = c.name
            if word == "email":
                expression = f"lower(trim({c.name}))"
            elif word in ("status", "type", "tier", "priority", "segment", "category", "channel", "source", "language"):
                expression = f"lower(trim({c.name}))" if rng.chance(0.6) else c.name
            elif word in ("code", "country_code", "currency_code"):
                expression = f"upper({c.name})"
            elif word in ("name", "title", "label", "city") and rng.chance(0.3):
                expression = f"trim({c.name})"
            items.append((expression, Col(c.name, "text")))
        elif c.kind in ("num", "flag") and rng.chance(0.2):
            items.append((f"coalesce({c.name}, 0)", Col(c.name, c.kind)))
        elif c.kind == "json":
            if rng.chance(0.5):
                items.append((c.name, Col(c.name, "json")))
            key = rng.pick(JSON_KEYS)
            expression = f"json_extract_string({c.name}, '{key}')" if rng.chance(0.5) else f"{c.name}::${key}"
            items.append((expression, Col(key if key not in names else f"{c.name}_{key}", "text")))
        else:
            items.append((c.name, Col(c.name, c.kind)))
    if "created_at" in names and rng.chance(0.35):
        items.append(("cast(created_at as date)", Col("created_date", "date")))
    if len(keys) > 1 and rng.chance(0.15):
        items.append((jinja(f"surrogate_key(['{pk}', '{keys[1].name}'])"), Col(f"{name}_key", "text")))
    out_names = Names()
    for _, col in items:
        out_names.used.add(col.name)
    if len(out_names.used) != len(items):
        raise GeneratorError(f"staging of {name} repeats a column")

    ts = "updated_at" if "updated_at" in names else "created_at" if "created_at" in names else None
    shape = rng.weighted([("plain", 45), ("renamed", 35), ("dedupe", 8), ("incremental", 5), ("filtered", 7)])
    predicate = None
    if shape in ("dedupe", "incremental") and ts is None:
        shape = "plain"
    if shape == "filtered":
        predicate = "is_deleted = 0" if "is_deleted" in names else f"created_at >= {SINCE_START}" if "created_at" in names else None
        shape = "filtered" if predicate else "plain"
    pii = any(c.name in ("email", "phone") for c in cols)
    entity = Entity(domain, name, pk, cols, items, shape, ts, predicate, pii)
    entity.out = [col for _, col in items]
    return entity


def staging_sql(e: Entity, system: str, table: str, dev_limit: bool) -> Tuple[str, bool]:
    """The SQL of one staging model, and whether it is incremental."""
    src = source_call(system, table)
    where = ""
    if e.shape == "filtered":
        where = f"\nwhere {e.predicate}"
    elif dev_limit and e.shape in ("plain", "renamed") and any(c.name == "created_at" for c in e.cols):
        where = f"\n{{% if target.name == 'dev' %}}\nwhere created_at >= {SINCE_START}\n{ENDIF}"
    if e.shape == "dedupe":
        window = f"row_number() over (partition by {e.pk} order by {e.ts} desc)"
        select = select_block(e.items + [(window, Col("rn", "num"))], "from source")
        outs = ",\n".join("    " + c.name for c in e.out)
        return (
            f"with source as (\n    select * from {src}\n),\n\n{cte('ranked', select)}\n\n"
            f"select\n{outs}\nfrom ranked\nwhere rn = 1\n",
            False,
        )
    if e.shape == "renamed":
        select = select_block(e.items, "from source" + where)
        return f"with source as (\n    select * from {src}\n),\n\n{cte('renamed', select)}\n\nselect * from renamed\n", False
    tail = f"from {src}{where}"
    if e.shape == "incremental":
        tail += f"\n{IF_INCREMENTAL}\nwhere {e.ts} > (select max({e.ts}) from {THIS})\n{ENDIF}"
    return select_block(e.items, tail) + "\n", e.shape == "incremental"


# ---------------------------------------------------------------------------------------------
# The builder: models in layers, each one made of the models before it
# ---------------------------------------------------------------------------------------------

STYLES = [("cte", 5), ("macro", 2), ("inline", 3)]  # how a model reads the models it is made of
CLASS_MIX = {
    "intermediate": [("staging", 45), ("intermediate", 55)],
    "marts": [("intermediate", 55), ("marts", 35), ("staging", 10)],
}
ALLOWED = {"intermediate": ("staging", "intermediate"), "marts": ("staging", "intermediate", "marts")}
RECIPES = {
    "intermediate": [("join", 28), ("aggregate", 22), ("window", 9), ("dedupe", 7), ("pivot", 4), ("derive", 12),
                     ("semi", 4), ("wide", 8), ("seed", 5), ("source", 2), ("period", 3), ("split", 2), ("chain", 3), ("mega", 1), ("introspect", 1)],
    "marts": [("join", 22), ("aggregate", 14), ("window", 5), ("dedupe", 2), ("pivot", 5), ("derive", 8),
              ("semi", 3), ("wide", 27), ("seed", 5), ("source", 2), ("period", 12), ("split", 3), ("chain", 4), ("mega", 1), ("introspect", 1)],
}


class Builder:
    def __init__(self, seed: int, n: int, documented: Optional[float]):
        self.rng = Rng(seed)
        self.docs = Rng(seed ^ 0xD0C5D0C5)  # which models the YAML documents: apart, so that --documented changes nothing else
        self.n = n
        self.documented = documented
        self.models: List[Model] = []
        self.names = set()
        self.by_key: Dict[str, List[Model]] = {}  # key column -> the models that have it
        self.dims: Dict[str, List[Model]] = {}  # key column -> the models with one row per key
        self.urn: Dict[str, List[Model]] = {"staging": [], "intermediate": [], "marts": []}
        self.entities: List[Entity] = []
        self.tables: List[SourceTable] = []
        self.systems: Dict[str, List[SourceTable]] = {}
        self.fresh: Dict[str, List[Model]] = {"staging": [], "intermediate": [], "marts": []}  # not read yet
        self.readers: Dict[str, int] = {}

    # -- sizes
    def sizes(self) -> Tuple[int, int, int]:
        staging = max(1, round(self.n * SHARES[0]))
        intermediate = max(1, round(self.n * SHARES[1]))
        marts = self.n - staging - intermediate
        if marts < 1:
            marts, intermediate = 1, self.n - staging - 1
        return staging, intermediate, marts

    # -- registry
    def claim(self, *candidates: str) -> str:
        options = [c for c in candidates if len(c) <= MAX_NAME]
        for candidate in options:
            if candidate not in self.names:
                self.names.add(candidate)
                return candidate
        base = options[-1] if options else candidates[-1][:MAX_NAME]
        for qualifier in QUALIFIERS:
            candidate = f"{base}_{qualifier}"
            if len(candidate) <= MAX_NAME and candidate not in self.names:
                self.names.add(candidate)
                return candidate
        short = base[: MAX_NAME - 5].rsplit("_", 1)[0]
        n = 2
        while f"{short}_{n}" in self.names:
            n += 1
        name = f"{short}_{n}"
        self.names.add(name)
        return name

    def register(self, model: Model) -> None:
        self.models.append(model)
        self.urn[model.layer].append(model)
        self.fresh[model.layer].append(model)
        for col in model.cols:
            if col.kind == "id":
                self.by_key.setdefault(col.name, []).append(model)
        if model.pk:
            self.dims.setdefault(model.pk, []).append(model)

    # -- choosing what a model is made of
    def pick(self, layer: str) -> Model:
        """A model to build on; models already read often are read more often."""
        rng = self.rng
        mix = [(cls, w) for cls, w in CLASS_MIX[layer] if self.urn[cls]]
        for _ in range(12):
            cls = rng.weighted(mix)
            urn = self.urn[cls]
            model = self.take_fresh(cls) if rng.chance(0.4) else None
            if model is None:
                model = urn[rng.below(len(urn))]
            if model.depth < MAX_DEPTH and len(model.cols) <= MAX_WIDTH:
                if rng.chance(0.5):
                    urn.append(model)
                return model
        staging = self.urn["staging"]
        return staging[rng.below(len(staging))]

    def take_fresh(self, cls: str) -> Optional[Model]:
        """A model of this class that no model reads yet."""
        fresh = self.fresh[cls]
        while fresh:
            i = self.rng.below(len(fresh))
            fresh[i], fresh[-1] = fresh[-1], fresh[i]
            model = fresh[-1]
            if self.readers.get(model.name):
                fresh.pop()
                continue
            return model
        return None

    def pick_from(self, models: List[Model], layer: str, exclude: Sequence[Model], grow: bool = False) -> Optional[Model]:
        """A model of this list that a model of `layer` may read and that is not in `exclude`."""
        rng = self.rng
        for _ in range(12):
            model = models[rng.below(len(models))]
            if any(model is other for other in exclude) or model.layer not in ALLOWED[layer]:
                continue
            if model.depth >= MAX_DEPTH or len(model.cols) > MAX_WIDTH:
                continue
            if grow and rng.chance(0.8):
                models.append(model)
            return model
        return None

    def joinable(self, key: str) -> bool:
        return len(self.by_key.get(key, ())) >= 2

    def choose(self, cols: Sequence[Col], must: Sequence[str], k: int) -> List[Col]:
        """About k of the columns, in their order, with the ones named in `must`."""
        chosen = {c.name for c in cols if c.name in must}
        rest = [c for c in cols if c.name not in chosen]
        chosen |= {c.name for c in self.rng.sample(rest, max(0, k - len(chosen)))}
        return [c for c in cols if c.name in chosen]

    def bind(self, models: Sequence[Model], style: str) -> Tuple[str, List[str]]:
        """How a query reads `models`: the import CTEs (or none) and what to write after FROM."""
        if style == "inline":
            return "", [ref(m.name) for m in models]
        if style == "macro":
            names = ", ".join(f"'{m.name}'" for m in models)
            return jinja(f"import_refs([{names}])"), [m.name for m in models]
        used = Names()
        cte_names = [used.take(plural(m.entity)) for m in models]
        imports = [cte(name, f"select * from {ref(m.name)}") for name, m in zip(cte_names, models)]
        return "with " + ",\n\n".join(imports), cte_names

    def finish_sql(self, style: str, header: str, select: str) -> str:
        """The select as the last statement, or as a CTE that `select *` reads."""
        if style != "inline" and self.rng.chance(0.5):
            return chain(header, [cte("final", select)], "select * from final")
        return chain(header, [], select)

    def filter_for(self, model: Model, alias: str) -> Optional[str]:
        return self.condition(model.cols, alias)

    def condition(self, cols: Sequence[Col], alias: str) -> Optional[str]:
        """A where condition on one of these columns, or None."""
        options = []
        for c in cols:
            if c.kind == "flag":
                options.append(f"{alias}.{c.name} = {0 if c.name in ('is_deleted', 'is_test') else 1}")
            elif c.kind == "text" and c.name.endswith("status"):
                options.append(f"{alias}.{c.name} <> 'cancelled'")
            elif c.kind == "num":
                options.append(f"{alias}.{c.name} > 0")
            elif c.kind == "ts" and c.name == "created_at":
                options.append(f"{alias}.{c.name} >= {SINCE_START}")
        return self.rng.pick(options) if options else None

    def derive(self, avail: List[Tuple[str, Col]]) -> Optional[Tuple[str, str, str]]:
        """One more column, computed from the ones in `avail` (expression, column): the
        expression, the name it would like and its kind."""
        rng = self.rng
        kinds = [(k, w) for k, w in (("num", 8), ("text", 6), ("ts", 6), ("date", 2), ("flag", 2), ("id", 1))
                 if any(c.kind == k for _, c in avail)]
        if not kinds:
            return None
        kind = rng.weighted(kinds)
        e, c = rng.pick([(e, c) for e, c in avail if c.kind == kind])
        t = rng.below(5)
        base = strip_ts(c.name)
        others = [(e2, c2) for e2, c2 in avail if c2.kind == kind and c2 is not c]
        if kind == "num":
            if t == 0 and others:
                e2, c2 = rng.pick(others)
                return jinja(f"safe_divide('{e}', '{e2}')"), f"{c.name}_per_{c2.name}", "num"
            if t == 1:
                return f"round({e}, 1)", f"{c.name}_rounded", "num"
            if t == 2:
                return f"coalesce({e}, 0)", f"{c.name}_filled", "num"
            if t == 3:
                band = f"case when {e} >= 100 then 'high' when {e} >= 10 then 'medium' else 'low' end"
                return band, f"{c.name}_band", "text"
            return f"if({e} > 0, 1, 0)", f"has_{c.name}", "flag"
        if kind == "text":
            if t == 0 and others:
                e2, c2 = rng.pick(others)
                return f"concat({e}, '-', {e2})", f"{c.name}_{c2.name}_label", "text"
            if t == 1:
                return f"upper({e})", f"{c.name}_upper", "text"
            if t == 2:
                return f"length({e})", f"{c.name}_length", "num"
            if t == 3:
                return f"coalesce(nullif(trim({e}), ''), 'n/a')", f"{c.name}_clean", "text"
            return f"substring({e}, 1, 3)", f"{c.name}_prefix", "text"
        if kind == "ts":
            if t == 0 and others:
                e2, c2 = rng.pick(others)
                return f"datediff({e2}, {e})", f"days_{strip_ts(c.name)}_to_{strip_ts(c2.name)}", "num"
            if t == 1:
                return f"cast({e} as date)", f"{base}_date", "date"
            if t == 2:
                return f"date_format({e}, '%Y-%m')", f"{base}_month", "text"
            if t == 3:
                return f"year({e})", f"{base}_year", "num"
            return jinja(f"days_since('{e}')"), f"days_since_{base}", "num"
        if kind == "date":
            if t < 2:
                return f"datediff(now(), {e})", f"days_since_{base}", "num"
            return f"date_format({e}, '%Y')", f"{base}_year", "text"
        if kind == "flag":
            return f"if({e} = 1, 'yes', 'no')", f"{c.name}_label", "text"
        return f"cast({e} as char)", f"{c.name}_text", "text"

    def derived(self, items: List[Tuple[str, Col]], outs: Names, count: int) -> None:
        """Up to `count` more columns, each computed from the ones chosen so far (not from each other)."""
        base = [(e, c) for e, c in items if not c.calc]
        seen = {e for e, _ in items}
        for _ in range(count):
            for _attempt in range(3):
                extra = self.derive(base)
                if extra and extra[0] not in seen:
                    seen.add(extra[0])
                    items.append((extra[0], Col(outs.take(extra[1]), extra[2], "", True)))
                    break

    # -- the recipes: each returns a Draft, or None when the models at hand do not fit
    # (all take the layer and whether an incremental model is wanted, though few use the second)
    def plan_join(self, layer: str, count: int) -> Optional[Tuple[List[Model], List[Tuple[int, str, int]]]]:
        """The first model and `count` - 1 more, each joined on a key an earlier one has."""
        rng = self.rng
        models = [self.pick(layer)]
        joins: List[Tuple[int, str, int]] = []
        for _ in range(count - 1):
            for _attempt in range(4):
                done = [(h, k) for h, k, _ in joins]
                pool = [(i, c.name) for i, m in enumerate(models) for c in m.cols
                        if c.kind == "id" and self.joinable(c.name) and (i, c.name) not in done]
                foreign = [(i, k) for i, k in pool if k != models[i].pk]
                if not pool:
                    break
                holder, key = rng.pick(foreign if foreign and rng.chance(0.75) else pool)
                other = None
                if key in self.dims and rng.chance(0.8):
                    other = self.pick_from(self.dims[key], layer, models, grow=True)
                if other is None:
                    other = self.pick_from(self.by_key[key], layer, models)
                if other is not None:
                    models.append(other)
                    joins.append((holder, key, len(models) - 1))
                    break
        return (models, joins) if joins else None

    def r_join(self, layer: str, inc: bool, count: int = 2) -> Optional[Draft]:
        rng = self.rng
        plan = self.plan_join(layer, count)
        if plan is None:
            return None
        models, joins = plan
        first = models[0]
        style = rng.weighted(STYLES)
        header, froms = self.bind(models, style)
        aliases = Names()
        al = [aliases.take(m.entity[0]) for m in models]
        outs = Names()
        ts = None
        if inc:
            stamps = [c.name for c in first.cols if c.kind == "ts"]
            ts = "updated_at" if "updated_at" in stamps else stamps[0] if stamps else None
        must = ([first.pk] if first.pk else []) + [k for h, k, _ in joins if h == 0] + ([ts] if ts else [])
        items: List[Tuple[str, Col]] = []
        for c in self.choose(first.cols, must, rng.between(4, 9)):
            items.append((f"{al[0]}.{c.name}", carry(outs, c)))
        for i in range(1, len(models)):
            other = models[i]
            key = next(k for _, k, n in joins if n == i)
            wanted = [c for c in other.cols if c.kind != "json" and c.name != key and c.name not in outs.used]
            for c in self.choose(wanted, [], rng.between(1, 3)):
                plain = c.name if c.name not in COMMON else f"{other.entity}_{c.name}"
                items.append((f"{al[i]}.{c.name}", carry(outs, c, plain, f"{other.entity}_{c.name}")))
        if rng.chance(0.35):
            self.derived(items, outs, rng.between(1, 2))
        tail = f"from {froms[0]} as {al[0]}"
        for holder, key, new in joins:
            how = rng.weighted([("left join", 70), ("join", 20), ("inner join", 10)])
            tail += f"\n{how} {froms[new]} as {al[new]}\n    on {al[new]}.{key} = {al[holder]}.{key}"
            shared = [c.name for c in models[new].cols if c.kind == "id" and c.name != key
                      and any(c2.name == c.name for c2 in models[holder].cols)]
            if shared and rng.chance(0.15):
                tail += f"\n    and {al[new]}.{shared[0]} = {al[holder]}.{shared[0]}"
        cond = self.filter_for(first, al[0]) if rng.chance(0.2) else None
        if cond:
            tail += f"\nwhere {cond}"
        if ts:
            tail += f"\n{IF_INCREMENTAL}\n{'and' if cond else 'where'} {al[0]}.{ts} > (select max({ts}) from {THIS})\n{ENDIF}"
        select = select_block(items, tail)
        pk = first.pk if first.pk in {c.name for _, c in items} else None
        names = [m.name for m in models]
        second = models[1]
        if len(models) > 2:
            descriptor = f"{plural(first.entity)}_joined"
        elif second.entity == first.entity:
            descriptor = f"{plural(first.entity)}_enriched"
        else:
            descriptor = f"{plural(first.entity)}_with_{plural(second.entity)}"
        text = ", ".join(dict.fromkeys(plural(m.entity).replace("_", " ") for m in models))
        return Draft(self.finish_sql(style, header, select), [c for _, c in items], pk, first.entity, first.domain, names,
                     1 + max(m.depth for m in models), descriptor, rng.weighted([("plain", 25), ("dim", 35), ("fact", 40)]),
                     f"{text[:1].upper() + text[1:]}, joined on their keys.", incremental=bool(ts))

    def r_wide(self, layer: str, inc: bool) -> Optional[Draft]:
        return self.r_join(layer, inc, self.rng.between(3, 4))

    def r_aggregate(self, layer: str, inc: bool, period: bool = False) -> Optional[Draft]:
        rng = self.rng
        model = self.pick(layer)
        ids = [c for c in model.cols if c.kind == "id" and c.name not in (model.pk, model.entity + "_id")]
        nums = [c for c in model.cols if c.kind == "num" and not c.calc]
        stamps = [c for c in model.cols if c.kind in ("ts", "date") and not c.calc]
        if (not ids and not period) or (period and not stamps):
            return None
        style = rng.weighted(STYLES)
        header, froms = self.bind([model], style)
        a = model.entity[0]
        outs = Names()
        items: List[Tuple[str, Col]] = []
        group: List[str] = []
        key = None
        if ids and (not period or rng.chance(0.5)):
            key = rng.pick(ids)
            items.append((f"{a}.{key.name}", Col(outs.take(key.name), "id")))
            group.append(f"{a}.{key.name}")
        if stamps and (period or rng.chance(0.3)):
            stamp = rng.pick(stamps)
            unit = rng.pick(["month", "month", "day"]) if period else "month"
            expression = f"date_format({a}.{stamp.name}, '%Y-%m')" if unit == "month" else f"cast({a}.{stamp.name} as date)"
            items.append((expression, Col(outs.take(f"{strip_ts(stamp.name)}_{unit}"), "text" if unit == "month" else "date", "", True)))
            group.append(expression)
        items.append(("count(*)", Col(outs.take(f"{model.entity}_count"), "num", "", True)))
        for c in rng.sample(nums, rng.between(0, 3)):
            fn = rng.pick(["sum", "sum", "avg", "max", "min"])
            prefix = {"sum": "total", "avg": "avg", "max": "max", "min": "min"}[fn]
            items.append((f"{fn}({a}.{c.name})", Col(outs.take(f"{prefix}_{c.name}"), "num", "", True)))
        for c in rng.sample([c for c in ids if key is None or c.name != key.name], 1 if rng.chance(0.3) else 0):
            items.append((f"count(distinct {a}.{c.name})", Col(outs.take(f"distinct_{c.name}"), "num", "", True)))
        if stamps and rng.chance(0.5):
            stamp = rng.pick(stamps)
            items.append((f"min({a}.{stamp.name})", Col(outs.take(f"first_{strip_ts(stamp.name)}"), stamp.kind, "", True)))
            items.append((f"max({a}.{stamp.name})", Col(outs.take(f"last_{strip_ts(stamp.name)}"), stamp.kind, "", True)))
        tail = f"from {froms[0]} as {a}"
        cond = self.filter_for(model, a) if rng.chance(0.25) else None
        if cond:
            tail += f"\nwhere {cond}"
        tail += "\ngroup by " + ", ".join(group)
        if rng.chance(0.1):
            tail += "\nhaving count(*) > 1"
        select = select_block(items, tail)
        base = key.name[: -len("_id")] if key is not None else ""
        entity = base if base in ALL_ENTITIES else model.entity
        if period:
            descriptor = f"{plural(model.entity)}_{'daily' if group[-1].startswith('cast') else 'monthly'}"
        else:
            descriptor = f"{plural(model.entity)}_by_{base or 'period'}"
        pk = key.name if key is not None and len(group) == 1 else None
        return Draft(self.finish_sql(style, header, select), [c for _, c in items], pk, entity, model.domain, [model.name],
                     model.depth + 1, descriptor, "agg", f"{sentence(plural(model.entity))}, summed up per {base or 'period'}.")

    def r_period(self, layer: str, inc: bool) -> Optional[Draft]:
        return self.r_aggregate(layer, inc, period=True)

    def r_window(self, layer: str, inc: bool) -> Optional[Draft]:
        rng = self.rng
        model = self.pick(layer)
        ids = [c for c in model.cols if c.kind == "id"]
        nums = [c for c in model.cols if c.kind == "num" and not c.calc]
        stamps = [c for c in model.cols if c.kind == "ts" and not c.calc]
        if not ids or not (stamps or nums):
            return None
        partition = rng.pick([c for c in ids if c.name != model.pk] or ids)
        order = rng.pick(stamps) if stamps else rng.pick(nums)
        style = rng.weighted(STYLES)
        header, froms = self.bind([model], style)
        a = model.entity[0]
        outs = Names()
        must = [partition.name, order.name] + ([model.pk] if model.pk else [])
        items = [(f"{a}.{c.name}", carry(outs, c)) for c in self.choose(model.cols, must, rng.between(5, 9))]
        over = f"partition by {a}.{partition.name} order by {a}.{order.name}"
        base = partition.name[: -len("_id")]
        windows: List[Tuple[str, Col]] = [(f"row_number() over ({over})", Col(outs.take(f"{model.entity}_seq"), "num", "", True))]
        for _ in range(rng.between(1, 2)):
            t = rng.below(6)
            if nums:
                m = rng.pick(nums)
                if t == 0:
                    windows.append((f"sum({a}.{m.name}) over ({over})", Col(outs.take(f"running_{m.name}"), "num", "", True)))
                elif t == 1:
                    windows.append((f"lag({a}.{m.name}) over ({over})", Col(outs.take(f"prev_{m.name}"), "num", "", True)))
                elif t == 2:
                    windows.append((f"rank() over (partition by {a}.{partition.name} order by {a}.{m.name} desc)",
                                    Col(outs.take(f"{m.name}_rank"), "num", "", True)))
                elif t == 3:
                    windows.append((f"avg({a}.{m.name}) over (partition by {a}.{partition.name})",
                                    Col(outs.take(f"avg_{m.name}_per_{base}"), "num", "", True)))
                elif t == 4:
                    windows.append((f"first_value({a}.{m.name}) over ({over})", Col(outs.take(f"first_{m.name}"), "num", "", True)))
                else:
                    windows.append((f"ntile(4) over (order by {a}.{m.name})", Col(outs.take(f"{m.name}_quartile"), "num", "", True)))
            else:
                windows.append((f"count(*) over (partition by {a}.{partition.name})", Col(outs.take(f"{base}_rows"), "num", "", True)))
        items += windows
        select = select_block(items, f"from {froms[0]} as {a}")
        pk = model.pk if model.pk in {c.name for _, c in items} else None
        return Draft(self.finish_sql(style, header, select), [c for _, c in items], pk, model.entity, model.domain, [model.name],
                     model.depth + 1, rng.pick([f"{plural(model.entity)}_sequenced", f"{plural(model.entity)}_ranked",
                                                f"{plural(model.entity)}_running_totals"]), "plain",
                     f"{sentence(plural(model.entity))} in order within each {base}.")

    def r_dedupe(self, layer: str, inc: bool) -> Optional[Draft]:
        rng = self.rng
        model = self.pick(layer)
        stamps = [c for c in model.cols if c.kind == "ts"]
        ids = [c for c in model.cols if c.kind == "id"]
        if not stamps or not ids:
            return None
        key = next((c for c in ids if c.name == model.pk), ids[0])
        stamp = next((c for c in stamps if c.name == "updated_at"), stamps[0])
        style = rng.weighted(STYLES)
        header, froms = self.bind([model], style)
        window = f"row_number() over (partition by r.{key.name} order by r.{stamp.name} desc) as rn"
        ranked = cte("ranked", f"select\n    r.*,\n    {window}\nfrom {froms[0]} as r")
        outs = ",\n".join("    " + c.name for c in model.cols)
        sql = chain(header, [ranked], f"select\n{outs}\nfrom ranked\nwhere rn = 1")
        return Draft(sql, list(model.cols), key.name, model.entity, model.domain, [model.name], model.depth + 1,
                     rng.pick([f"{plural(model.entity)}_latest", f"{plural(model.entity)}_deduplicated"]), "plain",
                     f"The latest row of every {model.entity}.")

    def r_pivot(self, layer: str, inc: bool) -> Optional[Draft]:
        rng = self.rng
        model = self.pick(layer)
        ids = [c for c in model.cols if c.kind == "id"]
        nums = [c for c in model.cols if c.kind == "num"]
        texts = [(c, word) for c in model.cols if c.kind == "text" for word in PIVOT_VALUES
                 if c.name == word or c.name.endswith("_" + word)]
        if not ids or not nums or not texts:
            return None
        column, word = rng.pick(texts)
        measure = rng.pick(nums)
        key = rng.pick([c for c in ids if c.name != model.pk] or ids)
        values = PIVOT_VALUES[word]
        outs = Names()
        items = [(key.name, Col(outs.take(key.name), "id"))] + [
            (None, Col(outs.take(f"{v}_{measure.name}"), "num", "", True)) for v in values
        ]
        listing = ", ".join(f"'{v}'" for v in values)
        source = ref(model.name)
        if rng.chance(0.5):
            body = jinja(f"sum_by('{column.name}', [{listing}], '{measure.name}')")
            sql = f"select\n    {key.name},\n{indent(body)}\nfrom {source}\ngroup by {key.name}\n"
        else:
            sql = (f"{{% set values = [{listing}] %}}\nselect\n    {key.name},\n"
                   f"{{%- for value in values %}}\n    sum(case when {column.name} = '{{{{ value }}}}' then {measure.name} else 0 end)"
                   f" as {{{{ value }}}}_{measure.name}{{{{ \",\" if not loop.last }}}}\n{{%- endfor %}}\n"
                   f"from {source}\ngroup by {key.name}\n")
        base = key.name[: -len("_id")]
        return Draft(sql, [c for _, c in items], key.name, base if base in ALL_ENTITIES else model.entity, model.domain,
                     [model.name], model.depth + 1, f"{plural(model.entity)}_by_{base}_and_{word}", "agg",
                     f"{sentence(measure.name)} per {base}, one column per {word}.")

    def r_derive(self, layer: str, inc: bool) -> Optional[Draft]:
        rng = self.rng
        model = self.pick(layer)
        style = rng.weighted(STYLES)
        header, froms = self.bind([model], style)
        a = model.entity[0]
        outs = Names()
        ts = None
        if inc:
            stamps = [c.name for c in model.cols if c.kind == "ts"]
            ts = "updated_at" if "updated_at" in stamps else stamps[0] if stamps else None
        must = ([model.pk] if model.pk else []) + ([ts] if ts else [])
        items = [(f"{a}.{c.name}", carry(outs, c)) for c in self.choose(model.cols, must, rng.between(4, 10))]
        before = len(items)
        self.derived(items, outs, rng.between(2, 4))
        if len(items) == before:
            return None
        tail = f"from {froms[0]} as {a}"
        cond = self.filter_for(model, a) if rng.chance(0.4) else None
        if cond:
            tail += f"\nwhere {cond}"
        if ts:
            tail += f"\n{IF_INCREMENTAL}\n{'and' if cond else 'where'} {a}.{ts} > (select max({ts}) from {THIS})\n{ENDIF}"
        select = select_block(items, tail)
        pk = model.pk if model.pk in {c.name for _, c in items} else None
        return Draft(self.finish_sql(style, header, select), [c for _, c in items], pk, model.entity, model.domain, [model.name],
                     model.depth + 1, rng.pick([f"{plural(model.entity)}_enriched", f"{plural(model.entity)}_classified",
                                                f"{plural(model.entity)}_with_flags"]), rng.pick(["plain", "fact"]),
                     f"{sentence(plural(model.entity))} with calculated columns.", incremental=bool(ts))

    def r_semi(self, layer: str, inc: bool) -> Optional[Draft]:
        rng = self.rng
        plan = self.plan_join(layer, 2)
        if plan is None:
            return None
        (first, other), ((_, key, _),) = plan
        style = rng.weighted(STYLES)
        header, froms = self.bind([first, other], style)
        a, b = "o", "s"
        outs = Names()
        must = [key] + ([first.pk] if first.pk else [])
        items = [(f"{a}.{c.name}", carry(outs, c)) for c in self.choose(first.cols, must, rng.between(4, 9))]
        cond = self.filter_for(other, b)
        inner = f"select {b}.{key} from {froms[1]} as {b}" + (f" where {cond}" if cond else "")
        if rng.chance(0.5):
            tail = f"from {froms[0]} as {a}\nwhere {a}.{key} in (\n{indent(inner)}\n)"
        else:
            extra = f" and {cond}" if cond else ""
            tail = (f"from {froms[0]} as {a}\nwhere exists (\n    select 1 from {froms[1]} as {b}\n"
                    f"    where {b}.{key} = {a}.{key}{extra}\n)")
        select = select_block(items, tail)
        pk = first.pk if first.pk in {c.name for _, c in items} else None
        return Draft(self.finish_sql(style, header, select), [c for _, c in items], pk, first.entity, first.domain,
                     [first.name, other.name], 1 + max(first.depth, other.depth),
                     f"{plural(first.entity)}_with_{other.entity}", "plain",
                     f"{sentence(plural(first.entity))} that have a matching {other.entity.replace('_', ' ')}.")

    def r_seed(self, layer: str, inc: bool) -> Optional[Draft]:
        rng = self.rng
        model = self.pick(layer)
        options = [(name, cols[0][0]) for name, (cols, _) in SEEDS.items() if any(c.name == cols[0][0] for c in model.cols)]
        if not options:
            return None
        seed, join_col = rng.pick(options)
        seed_cols = [Col(name, kind) for name, kind in SEEDS[seed][0]]
        style = rng.weighted(STYLES)
        header, froms = self.bind([model], style)
        a, b = model.entity[0], "l" if model.entity[0] != "l" else "k"
        outs = Names()
        must = [join_col] + ([model.pk] if model.pk else [])
        items = [(f"{a}.{c.name}", carry(outs, c)) for c in self.choose(model.cols, must, rng.between(4, 8))]
        for c in seed_cols[1:]:
            items.append((f"{b}.{c.name}", Col(outs.take(c.name, f"{join_col}_{c.name}"), c.kind)))
        tail = f"from {froms[0]} as {a}\nleft join {ref(seed)} as {b}\n    on {b}.{join_col} = {a}.{join_col}"
        select = select_block(items, tail)
        pk = model.pk if model.pk in {c.name for _, c in items} else None
        return Draft(self.finish_sql(style, header, select), [c for _, c in items], pk, model.entity, model.domain,
                     [model.name, seed], model.depth + 1, f"{plural(model.entity)}_with_{seed.split('_')[0]}", "dim",
                     f"{sentence(plural(model.entity))} with the columns of {seed.replace('_', ' ')}.")

    def r_source(self, layer: str, inc: bool) -> Optional[Draft]:
        """A model that reads a raw table itself, as models do that skipped staging."""
        rng = self.rng
        table = self.tables[rng.below(len(self.tables))]
        e = table.entity
        cols = [c for c in e.cols if c.kind != "json" and not c.name.endswith("_cents") and not c.name.startswith("_")]
        a = "r"
        outs = Names()
        src = source_call(table.system, table.name)
        if rng.chance(0.5):
            items = [(f"{a}.{c.name}", carry(outs, c)) for c in self.choose(cols, [e.pk], rng.between(4, 8))]
            sql = select_block(items, f"from {src} as {a}") + "\n"
            pk = e.pk
        else:
            keys = [c for c in cols if c.kind == "id" and c.name != e.pk]
            if not keys:
                return None
            key = rng.pick(keys)
            stamps = [c for c in cols if c.kind == "ts"]
            items = [(f"{a}.{key.name}", Col(outs.take(key.name), "id")), ("count(*)", Col(outs.take("row_count"), "num", "", True))]
            if stamps:
                items.append((f"max({a}.{stamps[0].name})", Col(outs.take(f"last_{strip_ts(stamps[0].name)}"), "ts", "", True)))
            sql = select_block(items, f"from {src} as {a}\ngroup by {a}.{key.name}") + "\n"
            pk = key.name
        return Draft(sql, [c for _, c in items], pk, e.name, e.domain, [], 1,
                     f"{e.plural}_{table.system.split('_')[-1]}_direct", "plain",
                     f"{sentence(e.plural)} read straight from the {table.system} source.", n_sources=1)

    def r_split(self, layer: str, inc: bool) -> Optional[Draft]:
        rng = self.rng
        model = self.pick(layer)
        stamps = [c for c in model.cols if c.kind == "ts"]
        if not stamps:
            return None
        stamp = rng.pick(stamps)
        style = rng.weighted(STYLES)
        header, froms = self.bind([model], style)
        outs = Names()
        wanted = self.choose(model.cols, [stamp.name] + ([model.pk] if model.pk else []), rng.between(4, 8))
        label = outs.take("age_band")
        columns = [(f"o.{c.name}", carry(outs, c)) for c in wanted]
        parts = []
        for band, op in (("recent", ">="), ("older", "<")):
            items = [(f"'{band}'", Col(label, "text"))] + columns
            tail = f"from {froms[0]} as o\nwhere o.{stamp.name} {op} date_sub(now(), interval 90 day)"
            parts.append(select_block(items, tail))
        sql = chain(header, [], "\n\nunion all\n\n".join(parts))
        pk = model.pk if model.pk in {c.name for _, c in columns} else None
        return Draft(sql, [Col(label, "text")] + [c for _, c in columns], pk, model.entity, model.domain, [model.name],
                     model.depth + 1, f"{plural(model.entity)}_by_age", "plain",
                     f"{sentence(plural(model.entity))} split into recent and older rows.")

    def r_chain(self, layer: str, inc: bool) -> Optional[Draft]:
        """A model made in many small steps, each one a CTE reading the one before."""
        rng = self.rng
        model = self.pick(layer)
        style = rng.weighted(STYLES)
        header, froms = self.bind([model], style)
        steps = Names()
        steps.used.update(froms)
        prev, cols = froms[0], self.choose(model.cols, [model.pk] if model.pk else [], rng.between(6, 14))
        ctes = []
        for _ in range(rng.between(4, 9)):
            outs = Names()
            items = [(f"p.{c.name}", carry(outs, c)) for c in cols]
            if len(items) > 16:
                keep = set(rng.sample(range(len(items)), 16))
                items = [item for i, item in enumerate(items) if i in keep or item[1].kind == "id"]
                outs = Names()
                outs.used.update(c.name for _, c in items)
            self.derived(items, outs, rng.between(1, 2))
            tail = f"from {prev} as p"
            cond = self.condition(cols, "p") if rng.chance(0.3) else None
            if cond:
                tail += f"\nwhere {cond}"
            name = steps.take(rng.pick(STEP_NAMES))
            ctes.append(cte(name, select_block(items, tail)))
            prev, cols = name, [c for _, c in items]
        sql = chain(header, ctes, f"select * from {prev}")
        pk = model.pk if model.pk in {c.name for c in cols} else None
        return Draft(sql, cols, pk, model.entity, model.domain, [model.name], model.depth + 1,
                     f"{plural(model.entity)}_{rng.pick(['prepared', 'refined', 'standardized', 'checked'])}", "plain",
                     f"{sentence(plural(model.entity))}, prepared in {len(ctes)} steps.")

    def r_mega(self, layer: str, inc: bool) -> Optional[Draft]:
        """Many selects over the same two models, one after the other: the biggest models of a real project."""
        rng = self.rng
        plan = self.plan_join(layer, 2)
        if plan is None:
            return None
        (first, other), ((_, key, _),) = plan
        header, froms = self.bind([first, other], "cte")
        outs = Names()
        label = outs.take("source_branch")
        taken = {c.name for c in first.cols}
        columns = [("f", c, carry(outs, c)) for c in self.choose(first.cols, [key] + ([first.pk] if first.pk else []), rng.between(10, 16))]
        wanted = [c for c in other.cols if c.kind != "json" and c.name != key and c.name not in taken]
        for c in self.choose(wanted, [], rng.between(3, 8)):
            plain = c.name if c.name not in COMMON else f"{other.entity}_{c.name}"
            columns.append(("o", c, carry(outs, c, plain, f"{other.entity}_{c.name}")))
        nums = [(a, c) for a, c, _ in columns if c.kind == "num"]
        calcs = [(a, c, Col(outs.take(f"{c.name}_adjusted"), "num", "", True)) for a, c in rng.sample(nums, rng.between(2, 4))]
        first_nums = [c for c in first.cols if c.kind == "num"]
        selects = []
        for branch in range(1, rng.between(6, 22) + 1):
            items = [(f"'branch_{branch:02d}'", Col(label, "text"))]
            items += [(f"{a}.{c.name}", out) for a, c, out in columns]
            items += [(f"{a}.{c.name} * {100 + branch} / 100", out) for a, c, out in calcs]
            tail = f"from {froms[0]} as f\nleft join {froms[1]} as o\n    on o.{key} = f.{key}"
            if first_nums:
                tail += f"\nwhere f.{first_nums[branch % len(first_nums)].name} > {branch}"
            selects.append(select_block(items, tail))
        out_cols = [Col(label, "text")] + [out for _, _, out in columns] + [out for _, _, out in calcs]
        sql = chain(header, [], "\n\nunion all\n\n".join(selects))
        return Draft(sql, out_cols, None, first.entity, first.domain, [first.name, other.name],
                     1 + max(first.depth, other.depth), f"{plural(first.entity)}_all_branches", "plain",
                     f"{sentence(plural(first.entity))} of every branch, in one table.")

    def r_introspect(self, layer: str, inc: bool) -> Optional[Draft]:
        """All the columns of a model but a few, the way a project does that asks the warehouse for them."""
        rng = self.rng
        model = self.pick(layer)
        droppable = [c.name for c in model.cols if c.kind != "id"]
        if len(model.cols) < 5 or len(droppable) < 2:
            return None
        gone = rng.sample(droppable, rng.between(1, 2))
        kept = [c for c in model.cols if c.name not in gone]
        listing = ", ".join(f"'{name}'" for name in gone)
        call = jinja(f"star_except(ref('{model.name}'), [{listing}])")
        sql = f"select\n    {call}\nfrom {ref(model.name)}\n"
        pk = model.pk if model.pk in {c.name for c in kept} else None
        return Draft(sql, kept, pk, model.entity, model.domain, [model.name], model.depth + 1,
                     f"{plural(model.entity)}_trimmed", "plain",
                     f"{sentence(plural(model.entity))} without {', '.join(gone).replace('_', ' ')}.")

    def r_union(self, entity: Entity) -> Draft:
        """The staging models of one entity, one per market, as one table."""
        rng = self.rng
        models = entity.instances[:MAX_UNION]
        labels = [m.name.split("__")[0].rsplit("_", 1)[-1] for m in models]
        columns = [c.name for c in entity.out]
        if rng.chance(0.5):
            relations = ", ".join(f"ref('{m.name}')" for m in models)
            listing = ", ".join(f"'{c}'" for c in columns)
            tagged = ", ".join(f"'{label}'" for label in labels)
            sql = jinja(f"union_all([{relations}], [{listing}], [{tagged}])") + "\n"
        else:
            selects = []
            for label, m in zip(labels, models):
                body = ",\n".join(f"    {c}" for c in columns)
                selects.append(f"select\n    '{label}' as market,\n{body}\nfrom {ref(m.name)}")
            sql = "\n\nunion all\n\n".join(selects) + "\n"
        return Draft(sql, [Col("market", "text")] + list(entity.out), None, entity.name, entity.domain, [m.name for m in models],
                     1 + max(m.depth for m in models), f"{entity.plural}_unioned", "plain",
                     f"{sentence(entity.plural)} of every market, one row per source row.")

    def document(self, layer: str, config: Dict[str, object]) -> Tuple[bool, bool]:
        """Whether the YAML lists the columns of a model, and whether it also holds its config."""
        listed = self.docs.chance(self.documented if self.documented is not None else DOCUMENTED[layer])
        in_yaml = self.docs.chance(0.4)
        return listed, bool(config) and listed and in_yaml

    # -- turning a draft into a model
    def finish(self, layer: str, d: Draft) -> Model:
        rng = self.rng
        plural_entity = plural(d.entity)
        domain = d.domain
        if layer == "intermediate":
            name = self.claim(f"int_{domain}__{d.descriptor}")
        else:
            prefix = {"agg": rng.pick(["rpt", "agg"]), "fact": "fct", "dim": "dim", "plain": "mart"}[d.kind]
            if d.kind == "dim":
                options = [f"dim_{d.entity}", f"dim_{d.descriptor}"]
            elif d.kind == "fact":
                options = [f"fct_{plural_entity}", f"fct_{d.descriptor}"]
            elif d.kind == "agg":
                options = [f"{prefix}_{d.descriptor}"]
            else:
                options = [f"mart_{domain}_{d.descriptor}"]
            name = self.claim(*options)
        config: Dict[str, object] = {}
        stamps = [c.name for c in d.cols if c.kind == "ts"]
        if layer == "intermediate":
            roll = rng.below(100)
            if roll < 4 and not d.incremental:
                config["materialized"] = "ephemeral"
            elif roll < 8 and not d.incremental:
                config["materialized"] = "table"
        else:
            if d.incremental:
                config["materialized"] = "incremental"
                if d.pk:
                    config["unique_key"] = d.pk
            elif rng.chance(0.08):
                config["materialized"] = "view"
            elif rng.chance(0.5):
                config["materialized"] = "table"
            if config.get("materialized") in (None, "table"):
                if d.pk and rng.chance(0.3):
                    config["shard_key"] = d.pk if rng.chance(0.5) else [d.pk]
                if stamps and rng.chance(0.25):
                    config["sort_key"] = [stamps[0]]
        if rng.chance(0.12):
            config["tags"] = [rng.pick(["daily", "hourly", "finance", "core", d.domain])]
        documented, in_yaml = self.document(layer, config)
        sql = d.sql
        if config and not in_yaml:
            sql = config_call(config) + "\n\n" + sql
        if rng.chance(0.08):
            sql = f"-- {d.description}\n" + sql
        directory = f"{layer}/{domain}"
        model = Model(name, layer, domain, d.entity, d.cols, d.pk, sql, d.refs, d.n_sources, d.depth, d.description,
                      config, in_yaml, documented, directory)
        self.register(model)
        for dependency in d.refs:
            self.readers[dependency] = self.readers.get(dependency, 0) + 1
        return model

    # -- the whole project
    def build(self) -> None:
        rng = self.rng
        n_staging, n_intermediate, n_marts = self.sizes()
        self.build_staging(n_staging)
        unions = [e for e in self.entities if len(e.instances) > 1]
        rng.shuffle(unions)
        unions = unions[: max(0, n_intermediate // 4)]
        for layer, count in (("intermediate", n_intermediate), ("marts", n_marts)):
            for i in range(count):
                if layer == "intermediate" and i < len(unions):
                    self.finish(layer, self.r_union(unions[i]))
                else:
                    self.finish(layer, self.make(layer))

    def make(self, layer: str) -> Draft:
        rng = self.rng
        inc = layer == "marts" and rng.chance(0.2)
        for _ in range(40):
            recipe = rng.weighted(RECIPES[layer])
            draft = getattr(self, "r_" + recipe)(layer, inc)
            if draft is not None:
                return draft
        raise GeneratorError(f"no recipe fits a model of the {layer} layer")

    def build_staging(self, count: int) -> None:
        rng = self.rng
        domains = list(DOMAINS)
        rng.shuffle(domains)
        pairs = [(d, e) for d in domains for e in DOMAINS[d]]
        if count <= len(pairs):
            plan = [(d, e, [None]) for d, e in pairs[:count]]
        else:
            per, extra = divmod(count, len(pairs))
            more = set(rng.sample(range(len(pairs)), extra))
            width = max(per + 1, len(MARKETS))
            plan = []
            for i, (d, e) in enumerate(pairs):
                k = per + (1 if i in more else 0)
                start = rng.below(width)
                plan.append((d, e, [market_name((start + j) % width) for j in range(k)]))
        for domain, name, markets in plan:
            entity = make_entity(rng, domain, name)
            self.entities.append(entity)
            for market in markets:
                self.stage(entity, domain if market is None else f"{domain}_{market}")

    def stage(self, e: Entity, system: str) -> None:
        rng = self.rng
        table = SourceTable(system, e.plural, e, declared=not rng.chance(0.03))
        self.tables.append(table)
        self.systems.setdefault(system, []).append(table)
        sql, incremental = staging_sql(e, system, table.name, dev_limit=rng.chance(0.08))
        config: Dict[str, object] = {}
        if incremental:
            config = {"materialized": "incremental", "unique_key": e.pk}
        if e.pii and rng.chance(0.5):
            config["tags"] = ["pii"]
        documented, in_yaml = self.document("staging", config)
        if config and not in_yaml:
            sql = config_call(config) + "\n\n" + sql
        name = self.claim(f"stg_{system}__{e.plural}")
        model = Model(name, "staging", e.domain, e.name, list(e.out), e.pk if e.pk in {c.name for c in e.out} else None, sql, [],
                      1, 1, f"{sentence(e.plural)} of the {system} system, cleaned up and renamed.", config, in_yaml, documented,
                      f"staging/{system}")
        e.instances.append(model)
        self.register(model)

    # -- checks that the project is what the generator meant to write
    def validate(self) -> None:
        known = set()
        sources = {(t.system, t.name) for t in self.tables}
        for m in self.models:
            if m.name in known:
                raise GeneratorError(f"model {m.name} is written twice")
            names = [c.name for c in m.cols]
            if len(set(names)) != len(names) or not names:
                raise GeneratorError(f"model {m.name} has repeated or no columns: {names}")
            for dependency in m.refs:
                if dependency not in known and dependency not in SEEDS:
                    raise GeneratorError(f"model {m.name} reads {dependency}, which is not made before it")
            written = set(re.findall(r"ref\('([^']+)'\)", m.sql))
            for listing in re.findall(r"import_refs\(\[([^\]]*)\]\)", m.sql):
                written.update(re.findall(r"'([^']+)'", listing))
            if written != set(m.refs):
                raise GeneratorError(f"model {m.name} reads {sorted(written)} but is meant to read {sorted(m.refs)}")
            if m.pk is not None and m.pk not in names:
                raise GeneratorError(f"the key {m.pk} of {m.name} is not one of its columns")
            if m.layer != "staging" and not (m.refs or m.n_sources):
                raise GeneratorError(f"model {m.name} reads nothing")
            known.add(m.name)
        if len(sources) != len(self.tables):
            raise GeneratorError("two source tables have the same name")


# ---------------------------------------------------------------------------------------------
# Files
# ---------------------------------------------------------------------------------------------


def sources_yaml(system: str, tables: List[SourceTable]) -> str:
    lines = ["version: 2", "", "sources:", f"  - name: {system}", f"    description: {yaml_string('Raw tables of the ' + system + ' system.')}",
             f"    database: raw_{system}", f"    schema: raw_{system}", "    tables:"]
    for table in tables:
        lines += [f"      - name: {table.name}", f"        description: {yaml_string('One row per ' + table.entity.name.replace('_', ' ') + '.')}"]
        if table.declared:
            lines.append("        columns:")
            for c in table.entity.cols:
                lines += [f"          - name: {c.name}", f"            data_type: {c.sql_type}"]
    return "\n".join(lines) + "\n"


def models_yaml(models: List[Model]) -> str:
    lines = ["version: 2", "", "models:"]
    for m in models:
        lines += [f"  - name: {m.name}", f"    description: {yaml_string(m.description)}"]
        if m.config_in_yaml:
            lines.append("    config:")
            lines += [f"      {key}: {yaml_value(value)}" for key, value in m.config.items()]
        lines.append("    columns:")
        for c in m.cols:
            lines.append(f"      - name: {c.name}")
            if c.name == m.pk:
                lines += ["        description: \"Primary key.\"", "        data_tests:", "          - unique", "          - not_null"]
    return "\n".join(lines) + "\n"


def seeds_yaml() -> str:
    lines = ["version: 2", "", "seeds:"]
    for name, (cols, _) in SEEDS.items():
        lines += [f"  - name: {name}", f"    description: {yaml_string('Lookup table ' + name.replace('_', ' ') + '.')}", "    columns:"]
        lines += [f"      - name: {column}" for column, _ in cols]
    return "\n".join(lines) + "\n"


def project_files(b: Builder, n: int, seed: int) -> Dict[str, str]:
    files: Dict[str, str] = {}
    n_staging, n_intermediate, n_marts = b.sizes()
    files["dbt_project.yml"] = f"""\
name: {PROJECT}
version: "1.0.0"
config-version: 2
profile: {PROJECT}

model-paths: ["models"]
macro-paths: ["macros"]
seed-paths: ["seeds"]

vars:
  start_date: "2020-01-01"

models:
  {PROJECT}:
    staging:
      +materialized: view
    intermediate:
      +materialized: view
    marts:
      +materialized: table
"""
    files["profiles.yml"] = f"""\
{PROJECT}:
  target: dev
  outputs:
    dev:
      type: singlestore
      host: "{{{{ env_var('SINGLESTORE_HOST') }}}}"
      port: "{{{{ env_var('SINGLESTORE_PORT', '3306') | as_number }}}}"
      user: "{{{{ env_var('SINGLESTORE_USER') }}}}"
      password: "{{{{ env_var('SINGLESTORE_PASS') }}}}"
      database: "{{{{ env_var('SINGLESTORE_DB') }}}}"
      schema: "{{{{ env_var('SINGLESTORE_DB') }}}}"
      threads: 4
    prod:
      type: singlestore
      host: "{{{{ env_var('SINGLESTORE_HOST') }}}}"
      port: "{{{{ env_var('SINGLESTORE_PORT', '3306') | as_number }}}}"
      user: "{{{{ env_var('SINGLESTORE_USER') }}}}"
      password: "{{{{ env_var('SINGLESTORE_PASS') }}}}"
      database: "{{{{ env_var('SINGLESTORE_DB') }}}}"
      schema: "{{{{ env_var('SINGLESTORE_DB') }}}}"
      threads: 16
"""
    files[".gitignore"] = "target/\nlogs/\ndbt_packages/\ndbt_internal_packages/\n"
    edges = sum(len(m.refs) for m in b.models)
    reads = sum(m.n_sources for m in b.models)
    files["README.md"] = f"""\
# {PROJECT}

A synthetic dbt project for SingleStore, written by `scripts/gen-project.py` of the dbt S2 repository:

    scripts/gen-project.py {n} <dir> --seed {seed}

{n} models: {n_staging} staging, {n_intermediate} intermediate and {n_marts} marts, over {len(b.tables)} source tables in
{len(b.systems)} source system{"" if len(b.systems) == 1 else "s"}; {edges} ref() calls, {reads} source() calls, {len(MACROS)} macros and {len(SEEDS)} seeds.
Nothing in it is real data and it needs no warehouse to be read: `dbt-s2 corpus --project .` traces it.

profiles.yml reads SINGLESTORE_HOST, SINGLESTORE_USER, SINGLESTORE_PASS, SINGLESTORE_DB and SINGLESTORE_PORT
(default 3306) from the environment. The same size and seed always give the same files.
"""
    files[MARKER] = f"generator: scripts/gen-project.py\nformat: {GENERATOR_FORMAT}\nmodels: {n}\nseed: {seed}\n"
    for name, text in MACROS.items():
        files[f"macros/{name}.sql"] = text
    for name, (cols, rows) in SEEDS.items():
        files[f"seeds/{name}.csv"] = "\n".join(",".join(r) for r in [[c for c, _ in cols]] + rows) + "\n"
    files["seeds/_seeds.yml"] = seeds_yaml()
    for system, tables in b.systems.items():
        files[f"models/staging/{system}/_{system}__sources.yml"] = sources_yaml(system, tables)
    by_directory: Dict[str, List[Model]] = {}
    for m in b.models:
        files[f"models/{m.directory}/{m.name}.sql"] = m.sql
        if m.documented:
            by_directory.setdefault(m.directory, []).append(m)
    for directory, models in by_directory.items():
        leaf = directory.split("/", 1)[1]
        stem = {"staging": f"_{leaf}__models", "intermediate": f"_int_{leaf}__models", "marts": f"_{leaf}__models"}[directory.split("/")[0]]
        files[f"models/{directory}/{stem}.yml"] = models_yaml(models)
    return files


def refuse(message: str) -> None:
    print(f"gen-project: {message}", file=sys.stderr)
    sys.exit(2)


def prepare(root: Path) -> None:
    """Make `root` ready for a new project: create it, or empty what a previous run wrote."""
    if root.exists() and not root.is_dir():
        refuse(f"{root} is not a directory")
    if root.exists() and any(root.iterdir()):
        if not (root / MARKER).is_file():
            refuse(f"{root} is not empty and was not written by this script; use a new directory")
        for name in OWNED:
            path = root / name
            if path.is_dir() and not path.is_symlink():
                shutil.rmtree(path)
            elif path.exists() or path.is_symlink():
                path.unlink()
    root.mkdir(parents=True, exist_ok=True)


def write(root: Path, files: Dict[str, str]) -> None:
    for relative in sorted(files):
        path = root.joinpath(*relative.split("/"))
        path.parent.mkdir(parents=True, exist_ok=True)
        with open(path, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(files[relative])


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        prog="gen-project.py",
        description="Write a synthetic dbt project for SingleStore (staging, intermediate, marts), for scale checks.",
        epilog="Then: dbt-s2 corpus --project <dir>",
    )
    parser.add_argument("models", metavar="n-models", type=int, help="how many models (at least 4)")
    parser.add_argument("dir", type=Path, help="where to write the project (new, empty, or an earlier output of this script)")
    parser.add_argument("--seed", type=int, default=1, help="same size and seed, same files (default 1)")
    parser.add_argument("--documented", type=float, metavar="FRACTION", help="share of models whose columns the YAML lists "
                        "(default 0.60 of staging, 0.25 of intermediate, 0.65 of marts)")
    args = parser.parse_args(argv)
    if args.models < 4:
        parser.error("n-models must be at least 4 (a model for each layer, and one more)")
    if args.documented is not None and not 0 <= args.documented <= 1:
        parser.error("--documented is a fraction between 0 and 1")
    builder = Builder(args.seed, args.models, args.documented)
    builder.build()
    builder.validate()
    files = project_files(builder, args.models, args.seed)
    prepare(args.dir)
    write(args.dir, files)
    n_staging, n_intermediate, n_marts = builder.sizes()
    print(f"gen-project: wrote {args.models} models ({n_staging} staging, {n_intermediate} intermediate, {n_marts} marts) over "
          f"{len(builder.tables)} source tables, {len(MACROS)} macros and {len(SEEDS)} seeds to {args.dir} (seed {args.seed})")
    print(f"gen-project: next: dbt-s2 corpus --project {args.dir}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
