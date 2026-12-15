{#
    Drops the tables and views you built in the warehouse, and keeps the recent ones.

    Yours are the ones whose name starts with your prefix, the schema of your target
    and `_`, as dbt-singlestore names them (`jim_staging_orders` for schema `jim`),
    and that the account you run it as created: a table of someone else's account is
    never dropped, whatever its name. It looks in the target's database and in every
    database this project builds in. A target whose schema is empty, `none` or `null`,
    or the same as its database, has no prefix, and then nothing is dropped.

    What was created in the last `keep_younger_than_days` days stays. A table or
    view whose creation time or creator SingleStore does not give is kept too.

    dbt S2 runs it from *Clean Up Warehouse*, after asking, with the days of the
    setting dbtS2.cleanup.graceDays. From a terminal:

        dbt run-operation cleanup_user_models --args '{keep_younger_than_days: 7}'
        dbt run-operation cleanup_user_models --args '{keep_younger_than_days: 7, dry_run: true}'

    The second one only lists what the first would drop.

    dbt S2 wrote this file. It is part of your project now: change what it
    selects when your project names its tables another way.
#}
{% macro cleanup_user_models(keep_younger_than_days=7, dry_run=false) %}
    {%- set written = target.schema | default('', true) | trim -%}
    {#- dbt Fusion reads `schema: none` as empty, dbt-core as the word: both mean no prefix. -#}
    {%- set prefix = "" if written | lower in ["none", "null"] else written -%}
    {%- set home = target.database | default('', true) | trim -%}
    {%- if prefix | length == 0 or prefix | lower == home | lower -%}
        {%- do log("Nothing dropped: target " ~ target.name ~ " has no prefix, since its schema is empty, none or null, or the same as its database.", info=true) -%}
        {{ return(none) }}
    {%- endif -%}
    {%- set plain = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_" -%}
    {%- for letter in prefix -%}
        {%- if letter not in plain -%}
            {%- do exceptions.raise_compiler_error("cleanup_user_models drops nothing: the schema " ~ prefix ~ " of target " ~ target.name ~ " holds more than letters, digits and _.") -%}
        {%- endif -%}
    {%- endfor -%}
    {%- if keep_younger_than_days is not number or keep_younger_than_days < 0 -%}
        {%- do exceptions.raise_compiler_error("cleanup_user_models drops nothing: keep_younger_than_days must be a whole number of days, 0 or more.") -%}
    {%- endif -%}
    {%- set days = keep_younger_than_days | int -%}

    {%- set databases = [home] -%}
    {%- for node in graph.nodes.values() -%}
        {%- if node.resource_type in ["model", "seed", "snapshot"] and node.database and node.database not in databases -%}
            {%- do databases.append(node.database) -%}
        {%- endif -%}
    {%- endfor -%}
    {%- set quoted = [] -%}
    {%- for database in databases -%}
        {%- do quoted.append("'" ~ database | replace("\\", "\\\\") | replace("'", "''") ~ "'") -%}
    {%- endfor -%}

    {#- The account of this session: current_user() is `name@host`, and a name may hold an @ itself. -#}
    {%- set me = run_query("select left(current_user(), char_length(current_user()) - locate('@', reverse(current_user())))") -%}
    {%- set account = me.columns[0].values()[0] -%}
    {%- set mine = prefix ~ "_" -%}
    {%- set listing -%}
        select table_schema, table_name, table_type, create_time
        from information_schema.tables
        where table_schema in ({{ quoted | join(", ") }})
          and left(table_name, {{ mine | length }}) = '{{ mine }}'
          and create_user = '{{ account | replace("\\", "\\\\") | replace("'", "''") }}'
          and table_type in ('BASE TABLE', 'VIEW')
          and create_time < date_sub(now(), interval {{ days }} day)
        order by table_type = 'BASE TABLE', table_schema, table_name
    {%- endset -%}
    {%- set found = run_query(listing) -%}
    {%- set schemas = found.columns[0].values() -%}
    {%- set names = found.columns[1].values() -%}
    {%- set types = found.columns[2].values() -%}
    {%- set created = found.columns[3].values() -%}

    {%- if names | length == 0 -%}
        {%- do log("Nothing to drop: no table or view in " ~ databases | join(", ") ~ " starts with " ~ mine ~ ", was created by " ~ account ~ " and more than " ~ days ~ " days ago.", info=true) -%}
        {{ return(none) }}
    {%- endif -%}
    {#- Views first: a view may read one of the tables. -#}
    {%- for index in range(names | length) -%}
        {%- set kind = "view" if types[index] == "VIEW" else "table" -%}
        {%- set relation = adapter.quote(schemas[index]) ~ "." ~ adapter.quote(names[index]) -%}
        {%- if dry_run -%}
            {%- do log("Would drop " ~ kind ~ " " ~ relation ~ ", created " ~ created[index], info=true) -%}
        {%- else -%}
            {%- do run_query("drop " ~ kind ~ " if exists " ~ relation) -%}
            {%- do log("Dropped " ~ kind ~ " " ~ relation ~ ", created " ~ created[index], info=true) -%}
        {%- endif -%}
    {%- endfor -%}
    {%- set kept = " Those created in the last " ~ days ~ " days stay." if days > 0 else "" -%}
    {%- do log(("Would drop " if dry_run else "Dropped ") ~ names | length ~ " tables and views that start with " ~ mine ~ " and that " ~ account ~ " created." ~ kept, info=true) -%}
{% endmacro %}
