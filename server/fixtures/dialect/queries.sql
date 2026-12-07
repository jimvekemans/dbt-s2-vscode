-- Dialect corpus: queries.
--
-- Measured: SingleStore 10.10.0 (the local container), 2026-12-07, as user dbt_s2_dialect, which may change rows,
-- tables, views, procedures and functions of database dbt_s2_dialect and nothing else
-- Format: `--@ <id> | <verdict> | <road> | <detail>`, then the statement, up to the next `--@`.
-- Verdicts: ran; denied (for rights, after reading it); unread (denied, or refused while a
-- routine body was compiled, before the engine read all of it: its twin with `) (` added is
-- not refused as syntax); refused (after reading it); syntax
-- (refused as syntax); unsupported (refused as not supported); documented (never sent: the
-- detail gives the documentation and the reason). The detail of a refusal is the engine's
-- code and message. Roads: http (the engine's HTTP API, text as written; its connections are
-- pooled); session <name> (the entries of one session together, through the container's own
-- client); none.
-- Written by server/scripts/measure-dialect.py; the verdicts are not edited by hand.

--@ query-001 | ran | http
create table s (a int not null, b varchar(40), c double, d date, primary key (a), shard key (a))

--@ query-002 | ran | http
create table t (id bigint not null, s_a int, name text, amount decimal(12,2), created datetime(6), j json, sort key (created), shard key (id))

--@ query-003 | ran | http
create reference table codes (code char(2) not null, label varchar(40), primary key (code))

--@ query-004 | ran | http
create rowstore table r (k int not null, v text, n int, primary key (k), key (n))

--@ query-005 | ran | http
create table e (id int not null, emb vector(3), body text, shard key (id), fulltext using version 2 ft_body (body))

--@ query-006 | ran | http
insert into s values (1, 'one', 1.5, '2026-01-01'), (2, 'two', 2.5, '2026-02-01'), (3, null, null, null)

--@ query-007 | ran | http
insert into t values
    (1, 1, 'alpha', 10.00, '2026-01-01 10:00:00', '{"k":1,"arr":[1,2,3],"o":{"x":"y"},"s":"txt"}'),
    (2, 2, 'beta', 20.50, '2026-01-02 11:00:00', '{"k":2,"arr":[],"o":{"x":"z"},"s":"more"}'),
    (3, null, 'gamma', null, null, null)

--@ query-008 | ran | http
insert into codes values ('BE', 'Belgium'), ('NL', 'Netherlands')

--@ query-009 | ran | http
insert into r values (1, 'x', 10), (2, 'y', 20)

--@ query-010 | ran | http
insert into e values (1, '[1,0,0]', 'red apple pie'), (2, '[0,1,0]', 'green pear tart')

--@ query-011 | ran | http
select 1

--@ query-012 | ran | http
select 1 as x, 'a' as y, null as z

--@ query-013 | ran | http
select * from s

--@ query-014 | ran | http
select s.* from s

--@ query-015 | ran | http
select a, b from s where a > 1 and b is not null

--@ query-016 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'escape '!'' at line 1
select a from s where b like 'o%' escape '!'

--@ query-017 | ran | http
select a from s where b not like '%o'

--@ query-018 | ran | http
select a from s where a between 1 and 2

--@ query-019 | ran | http
select a from s where a not between 1 and 2

--@ query-020 | ran | http
select a from s where a in (1, 2, 3)

--@ query-021 | ran | http
select a from s where a not in (select s_a from t where s_a is not null)

--@ query-022 | ran | http
select a from s where exists (select 1 from t where t.s_a = s.a)

--@ query-023 | ran | http
select a from s where not exists (select 1 from t where t.s_a = s.a)

--@ query-024 | ran | http
select a from s where b rlike '^o'

--@ query-025 | ran | http
select a from s where b regexp 't.o'

--@ query-026 | ran | http
select a from s where b is null or c is not null

--@ query-027 | ran | http
select a from s where (a, b) in ((1, 'one'), (2, 'two'))

--@ query-028 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '(select s_a from t)' at line 1
select a from s where a = any (select s_a from t)

--@ query-029 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'all (select s_a from t where s_a < 2)' at line 1
select a from s where a > all (select s_a from t where s_a < 2)

--@ query-030 | ran | http
select distinct b from s

--@ query-031 | ran | http
select distinctrow b from s

--@ query-032 | ran | http
select all a from s

--@ query-033 | ran | http
select a, count(*) as n from s group by a

--@ query-034 | ran | http
select b, count(*) from s group by b having count(*) > 0

--@ query-035 | ran | http
select b, sum(a) from s group by 1 order by 2 desc

--@ query-036 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'with rollup' at line 1
select b, sum(a) from s group by b with rollup

--@ query-235 | ran | http
select b, sum(a) from s group by rollup (b)

--@ query-236 | ran | http
select b, d, sum(a) from s group by cube (b, d)

--@ query-237 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'sets ((b), (d), ())' at line 1
select b, d, sum(a) from s group by grouping sets ((b), (d), ())

--@ query-238 | ran | http
select b, grouping(b), sum(a) from s group by rollup (b)

--@ query-037 | ran | http
select a from s order by a desc limit 2

--@ query-038 | ran | http
select a from s order by a limit 1, 2

--@ query-039 | ran | http
select a from s order by a limit 2 offset 1

--@ query-040 | ran | http
select a from s order by b is null, b asc

--@ query-041 | ran | http
select a from s order by a nulls first

--@ query-042 | ran | http
select s.a, t.name from s join t on t.s_a = s.a

--@ query-043 | ran | http
select s.a, t.name from s inner join t on t.s_a = s.a

--@ query-044 | ran | http
select s.a, t.name from s left join t on t.s_a = s.a

--@ query-045 | ran | http
select s.a, t.name from s left outer join t on t.s_a = s.a

--@ query-046 | ran | http
select s.a, t.name from s right join t on t.s_a = s.a

--@ query-047 | ran | http
select s.a, t.name from s full outer join t on t.s_a = s.a

--@ query-048 | ran | http
select s.a, codes.code from s cross join codes

--@ query-049 | ran | http
select s.a, codes.code from s, codes

--@ query-050 | ran | http
select s.a, x.b from s join s as x using (a)

--@ query-051 | ran | http
select x.a, y.k from s as x join r as y on y.k = x.a

--@ query-052 | ran | http
select x.a, y.k from s x join r y on y.k = x.a

--@ query-053 | ran | http
select s.a from s natural join r

--@ query-054 | ran | http
select s.a, t.name from s straight_join t on t.s_a = s.a

--@ query-055 | ran | http
select s.a from s join (t join r on r.k = t.id) on t.s_a = s.a

--@ query-056 | ran | http
select s.a, t.name from s join t on t.s_a = s.a join r on r.k = s.a left join codes on codes.code = s.b

--@ query-057 | ran | http
select a, b from s where a = 1 union select s_a, name from t

--@ query-058 | ran | http
select a from s union all select s_a from t

--@ query-059 | ran | http
select a from s union distinct select s_a from t

--@ query-060 | ran | http
select a from s except select s_a from t

--@ query-061 | ran | http
select a from s minus select s_a from t

--@ query-062 | ran | http
select a from s intersect select s_a from t

--@ query-063 | ran | http
(select a from s order by a limit 1) union all (select s_a from t order by s_a limit 1)

--@ query-064 | ran | http
select a from s union all select s_a from t order by 1 limit 3

--@ query-065 | ran | http
with x as (select a from s) select * from x

--@ query-066 | ran | http
with x (n) as (select a from s), y as (select n from x where n > 1) select n from y

--@ query-067 | refused | http | 2730 Unsupported recursive common table expression query shape: recursive CTE select cannot be materialized.
with recursive c (n) as (select 1 union all select n + 1 from c where n < 5) select n from c

--@ query-068 | ran | http
select * from (select a, b from s) as sub where sub.a > 1

--@ query-069 | ran | http
select * from (select a from s) sub

--@ query-070 | ran | http
select (select max(a) from s) as m

--@ query-071 | ran | http
select a, (select count(*) from t where t.s_a = s.a) as n from s

--@ query-072 | ran | http
select a, row_number() over (order by a) as rn from s

--@ query-073 | ran | http
select a, rank() over (partition by b order by a desc) from s

--@ query-074 | ran | http
select a, dense_rank() over w, percent_rank() over w from s window w as (order by a)

--@ query-075 | ran | http
select a, sum(a) over (order by a rows between unbounded preceding and current row) from s

--@ query-076 | ran | http
select a, avg(c) over (order by a rows between 1 preceding and 1 following) from s

--@ query-077 | ran | http
select a, sum(a) over (order by a range between unbounded preceding and current row) from s

--@ query-245 | ran | http
select a, lag(a) over (order by a), lead(a) over (order by a) from s

--@ query-246 | ran | http
select a, lag(a, 1) over (order by a), lead(a, 2) over (order by a) from s

--@ query-078 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ', 0) over (order by a) from s' at line 1
select a, lead(a, 1, 0) over (order by a) from s

--@ query-079 | ran | http
select a, first_value(a) over (order by a), last_value(a) over (order by a), nth_value(a, 2) over (order by a) from s

--@ query-247 | ran | http
select a, ntile(2) over (order by a) from s

--@ query-080 | unsupported | http | 1706 Feature 'CUME_DIST window function' is not supported by SingleStore.
select a, cume_dist() over (order by a) from s

--@ query-081 | ran | http
select count(*), count(b), count(distinct b), sum(a), avg(c), min(d), max(d) from s

--@ query-082 | ran | http
select group_concat(b order by b separator ', ') from s

--@ query-083 | ran | http
select stddev(c), variance(c), stddev_samp(c), var_pop(c) from s

--@ query-084 | ran | http
select approx_count_distinct(a), approx_percentile(c, 0.5), median(c) from s

--@ query-085 | ran | http
select any_value(b), bit_and(a), bit_or(a), bit_xor(a) from s

--@ query-086 | ran | http
select json_agg(b) from s

--@ query-087 | ran | http
select a + 1, a - 1, a * 2, a / 2, a div 2, a % 2, a mod 2, -a, +a from s

--@ query-088 | ran | http
select a & 1, a | 2, a ^ 3, ~a, a << 1, a >> 1 from s

--@ query-089 | ran | http
select a = 1, a <> 1, a != 1, a < 1, a <= 1, a > 1, a >= 1, a <=> null from s

--@ query-090 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'xor a < 3 from s' at line 1
select a > 1 and b is not null, a > 1 or b is null, not a > 1, a > 1 xor a < 3 from s

--@ query-091 | ran | http
select a && 1, a || 0, !a from s

--@ query-092 | ran | http
select b is true, b is not false, b is unknown from s

--@ query-093 | ran | http
select case a when 1 then 'one' when 2 then 'two' else 'many' end from s

--@ query-094 | ran | http
select case when a > 1 then 'big' else 'small' end as size from s

--@ query-095 | ran | http
select if(a > 1, 'big', 'small'), ifnull(b, '-'), nullif(a, 1), coalesce(b, 'none') from s

--@ query-096 | ran | http
select cast(a as char), cast(c as signed), cast(d as datetime), cast('1.5' as decimal(10, 2)) from s

--@ query-097 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'using utf8mb4) from s' at line 1
select convert(a, char), convert(b using utf8mb4) from s

--@ query-098 | ran | http
select a :> text, c :> bigint, d :> datetime(6), '1' :> int from s

--@ query-099 | ran | http
select a !:> text from s

--@ query-100 | ran | http
select a :> bigint not null from s

--@ query-101 | ran | http
select b :> varchar(10) collate utf8mb4_bin from s

--@ query-102 | ran | http
select (split(b, 'n') :> array(text))[0] from s where b is not null

--@ query-103 | ran | http
select (split(b, 'n') :> array(text null))[0] from s where b is not null

--@ query-104 | ran | http
select length(split(b, 'n') :> array(text)) from s where b is not null

--@ query-105 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'collate utf8mb4_general_ci from s' at line 1
select binary b, b collate utf8mb4_general_ci from s

--@ query-106 | ran | http
select concat(b, '-', a), concat_ws(',', a, b), lower(b), upper(b), length(b), char_length(b) from s

--@ query-107 | ran | http
select substring(b, 1, 2), substr(b, 2), substring(b from 1 for 2), left(b, 1), right(b, 1), trim(b), ltrim(b), rtrim(b) from s

--@ query-108 | ran | http
select trim(leading 'o' from b), trim(trailing 'e' from b), trim(both ' ' from b) from s

--@ query-109 | ran | http
select replace(b, 'o', '0'), reverse(b), lpad(b, 5, '*'), rpad(b, 5, '*'), instr(b, 'n'), locate('n', b), position('n' in b) from s

--@ query-239 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'repeat(b, 2) from s' at line 1
select repeat(b, 2) from s

--@ query-110 | ran | http
select regexp_replace(b, 'o+', '0'), regexp_instr(b, 'n'), regexp_substr(b, '[a-z]+') from s

--@ query-111 | ran | http
select now(), current_timestamp, current_timestamp(), current_date, current_date(), curdate(), utc_timestamp() from s

--@ query-112 | ran | http
select date_add(d, interval 1 day), date_sub(d, interval 2 month), d + interval 1 week, d - interval 3 hour from s

--@ query-113 | ran | http
select datediff(d, '2026-01-01'), timestampdiff(day, d, now()), timestampadd(minute, 5, d) from s

--@ query-114 | ran | http
select extract(year from d), year(d), month(d), day(d), dayofweek(d), week(d), quarter(d), hour(created), minute(created) from s join t on t.s_a = s.a

--@ query-115 | ran | http
select date_format(d, '%Y-%m'), str_to_date('2026-01-02', '%Y-%m-%d'), date_trunc('month', d), last_day(d), unix_timestamp(d), from_unixtime(0) from s

--@ query-116 | ran | http
select time_bucket('1d', created), time_bucket('1h', created, '2026-01-01') from t

--@ query-117 | ran | http
select first(name, created), last(name, created) from t

--@ query-118 | ran | http
select abs(c), ceil(c), floor(c), round(c, 1), truncate(c, 0), sqrt(a), power(a, 2), pow(a, 3), exp(1), ln(a), log(10, a), log2(a), log10(a) from s

--@ query-119 | ran | http
select greatest(a, 2), least(a, 2), sign(c), pi(), rand(), crc32(b), md5(b), sha1(b), sha2(b, 256) from s

--@ query-120 | ran | http
select hex(b), unhex('41'), to_base64(b), from_base64('YQ=='), conv(a, 10, 2), bin(a) from s

--@ query-248 | ran | http
select convert_tz(created, '+00:00', '+01:00') from t

--@ query-249 | ran | http
select to_char(d, 'YYYY-MM') from s

--@ query-250 | ran | http
select to_date('2026-01-02', 'YYYY-MM-DD')

--@ query-251 | ran | http
select dayname(d), monthname(d) from s

--@ query-121 | ran | http
select j::k, j::$s, j::%k, j::o::x, j::o::$x from t

--@ query-122 | ran | http
select j::`k`, j::`o`::$`x` from t

--@ query-123 | ran | http
select json_extract_string(j, 's'), json_extract_bigint(j, 'k'), json_extract_double(j, 'k'), json_extract_json(j, 'o'), json_length(j::arr) from t

--@ query-124 | ran | http
select json_build_object('a', a, 'b', b), json_build_array(a, b), json_array_contains_double(json_build_array(1, 2), 1) from s

--@ query-125 | ran | http
select json_set_string(j, 'n', 'v'), json_delete_key(j, 'k'), json_keys(j), json_get_type(j) from t

--@ query-126 | ran | http
select table_col.table_col from t join table(json_to_array(t.j::arr)) as table_col

--@ query-127 | ran | http
select v.table_col from t join table(json_to_array(j::arr)) v where t.id = 1

--@ query-128 | refused | http | 1994 A non-scalar value ' CREATE_ARRAY(?)' is used as a scalar
select * from table(create_array(2))

--@ query-129 | ran | http
select emb <*> '[1,0,0]' :> vector(3) as score from e order by score desc limit 1

--@ query-130 | ran | http
select emb <-> '[1,0,0]' :> vector(3) as distance from e order by distance limit 1

--@ query-131 | ran | http
select dot_product(emb, '[1,0,0]' :> vector(3)), euclidean_distance(emb, '[0,0,1]' :> vector(3)), vector_num_elements(emb) from e

--@ query-132 | refused | http | 2770 Leaf Error (127.0.0.1:3307): FullTextSearch on table that does not have a FULLTEXT (version 1) index
select id, match (body) against ('apple') as score from e where match (body) against ('apple')

--@ query-133 | ran | http
select id from e where match (table e) against ('body:pear')

--@ query-134 | ran | http
select id, bm25(e, 'body:apple') as score from e order by score desc

--@ query-135 | ran | http
select a from s where a = 1 for update

--@ query-136 | ran | http
select a from s lock in share mode

--@ query-137 | ran | http
select sql_no_cache a from s

--@ query-138 | unsupported | http | 1706 Feature 'SQL_CALC_FOUND_ROWS' is not supported by SingleStore.
select sql_calc_found_rows a from s limit 1

--@ query-139 | ran | http
select found_rows()

--@ query-140 | ran | http
select high_priority straight_join a from s

--@ query-141 | ran | http
select a from s use index (primary)

--@ query-142 | ran | http
select a from s force index (primary) where a = 1

--@ query-143 | ran | http
select a from s ignore index (primary)

--@ query-144 | ran | http
select s.a, t.name from s join t with (table_convert_subselect = true) on t.s_a = s.a

--@ query-145 | ran | http
select with (leaf_pushdown = true) a from s

--@ query-146 | ran | http
select a from s option (resource_pool = default_pool)

--@ query-147 | ran | http
select s.a from s join t on t.s_a = s.a option (interpreter_mode = interpret_first)

--@ query-148 | ran | http
select /*+ hint */ a from s

--@ query-149 | ran | http
select a /* a comment */ from s -- trailing comment

--@ query-150 | ran | http
select a # hash comment
from s

--@ query-151 | ran | http
select `a`, `b` as `the b` from `s`

--@ query-152 | ran | http
select s.`a`, dbt_s2_dialect.s.b from dbt_s2_dialect.s

--@ query-153 | ran | http
select 'it''s', 'it\'s', "double" from s limit 1

--@ query-244 | refused | http | 1054 Unknown column 'n' in 'field list'
select n'nat'

--@ query-242 | refused | http | 1054 Unknown column '_utf8mb4' in 'field list'
select _utf8mb4'x'

--@ query-243 | refused | http | 1054 Unknown column '_utf8mb4' in 'field list'
select _utf8mb4 'x'

--@ query-240 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ''b'' at line 1
select 'a' 'b'

--@ query-154 | ran | http
select x'4142', 0x4142, b'0101', 0b0101, 1e3, .5, 5., -0.0 from s limit 1

--@ query-241 | ran | http
select true, false, null

--@ query-155 | refused | http | 1054 Unknown column 'unknown' in 'field list'
select true, false, null, unknown

--@ query-156 | refused | http | 1054 Unknown column 'date' in 'field list'
select date '2026-01-01', timestamp '2026-01-01 10:00:00', time '10:00:00'

--@ query-157 | ran | http
select @@version, @@session.sql_mode, @@global.max_connections

--@ query-158 | refused | http | 2508 Unknown user-defined variable @`undefined_variable` being used before being set. A user defined variable's value can be set via running `select <value> into @<variable name>`. Ensure that this variable is set by running 'select @`undefined_variable`'. Also note that user-defined variables are scoped to the session in which they're declared, much like temporary tables.
select @undefined_variable

--@ query-159 | ran | http
select database(), user(), current_user(), connection_id(), last_insert_id(), row_count()

--@ query-160 | ran | http
select a from s where a = 1 into @v

--@ query-161 | ran | http
select a, b from s where a = 1 into @v1, @v2

--@ query-162 | ran | http
select a into @v from s where a = 1

--@ query-163 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/select/ | names a file
select a from s into outfile '/tmp/dbt_s2_dialect_none/a.csv'

--@ query-164 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/select/ | names a file
select a, b from s into outfile '/tmp/dbt_s2_dialect_none/a.csv' fields terminated by ',' enclosed by '"' escaped by '\\' lines terminated by '\n'

--@ query-165 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/select/ | names a file
select a from s order by a limit 1 into outfile '/tmp/dbt_s2_dialect_none/a.csv'

--@ query-166 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/select/ | names a place outside the container
select a from s into fs '/tmp/dbt_s2_dialect_none/a.csv'

--@ query-167 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/select/ | names a place outside the container
select a from s into s3 'bucket/prefix' config '{"region":"us-east-1"}' credentials '{}'

--@ query-168 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/select/ | names a place outside the container
select a from s into gcs 'bucket/prefix' config '{}' credentials '{}'

--@ query-169 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/select/ | names a place outside the container
select a from s into azure 'container/prefix' credentials '{}'

--@ query-170 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/select/ | names a place outside the container
select a from s into kafka 'host.example:9092/topic'

--@ query-171 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/select/ | names a place outside the container
select a from s into hdfs 'hdfs://host.example:8020/path'

--@ query-172 | documented | none | https://docs.singlestore.com/cloud/reference/sql-reference/data-manipulation-language-dml/select/ | names a place outside the container
select a from s into link some_link 'bucket/prefix'

--@ query-173 | refused | http | 1054 Unknown column 'dumpfile_none' in 'into clause'
select a from s into dumpfile_none

--@ query-174 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
select a from s limit

--@ query-175 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
select a from s where

--@ query-176 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
select a from s group by

--@ query-177 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'from s' at line 1
select from s

--@ query-178 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'from s' at line 1
select a, from s

--@ query-179 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'a' at line 1
select a from s order a

--@ query-180 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'y' at line 1
select a from s x y

--@ query-181 | ran | http
select a from (select a from s)

--@ query-182 | ran | http
select a from s join t

--@ query-183 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
select a from s left join t

--@ query-184 | ran | http
select a from s full join t on t.s_a = s.a

--@ query-185 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ')' at line 1
select a from s where a in ()

--@ query-186 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '= 1' at line 1
select a from s where a = = 1

--@ query-187 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '-1' at line 1
select a from s limit -1

--@ query-188 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
select a from s limit 1 offset

--@ query-189 | ran | http
select count(*) over () from s

--@ query-190 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'row_number() over (order by a) = 1' at line 1
select a from s qualify row_number() over (order by a) = 1

--@ query-191 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'ilike 'x'' at line 1
select a from s where a ilike 'x'

--@ query-192 | ran | http
select a from s order by a nulls last

--@ query-193 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'fetch first 1 rows only' at line 1
select a from s fetch first 1 rows only

--@ query-194 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '1 a from s' at line 1
select top 1 a from s

--@ query-195 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'int from s' at line 1
select a::int from s

--@ query-196 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '::b from s' at line 1
select (a)::b from s

--@ query-197 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '::b from s' at line 1
select a :> json::b from s

--@ query-198 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '<*>' at line 1
select emb <*> emb <*> emb from e

--@ query-199 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ' unsigned'
select -1 :> unsigned

--@ query-200 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'null from s' at line 1
select a not null from s

--@ query-201 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near ' int not in (1) from s'
select a :> int not in (1) from s

--@ query-202 | ran | http
select a from s where a in (select a from s limit 1)

--@ query-203 | refused | http | 1242 Subquery returns more than 1 row
select a from s where a = (select a from s)

--@ query-204 | refused | http | 1146 Table 'dbt_s2_dialect.missing_table' doesn't exist
select a from missing_table

--@ query-205 | refused | http | 1054 Unknown column 'missing_column' in 'field list'
select missing_column from s

--@ query-206 | refused | http | 1128 Function 'dbt_s2_dialect.no_such_function' is not defined
select a from s where no_such_function(a) = 1

--@ query-207 | denied | http | 1044 Access denied for user 'dbt_s2_dialect'@'%' to database 'l7_elsewhere'
select a from l7_elsewhere.s

--@ query-208 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '' at line 1
select a from l7_elsewhere.s where

--@ query-209 | ran | http
select * from information_schema.tables where table_schema = database()

--@ query-210 | ran | http
select table_name, column_name, data_type from information_schema.columns where table_schema = 'dbt_s2_dialect' order by 1, 2

--@ query-211 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'values row(1, 'a'), row(2, 'b')' at line 1
values row(1, 'a'), row(2, 'b')

--@ query-212 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'table s' at line 1
table s

--@ query-213 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'now' at line 1
select a from s as of now

--@ query-214 | ran | http
select 1 from dual

--@ query-215 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'procedure analyse()' at line 1
select a from s procedure analyse()

--@ query-216 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '(p0)' at line 1
select a from s partition (p0)

--@ query-217 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '(10 percent)' at line 1
select a from s tablesample (10 percent)

--@ query-218 | ran | http
select a from s window w as (order by a)

--@ query-219 | ran | http
select a, sum(a) over w from s window w as (partition by b order by a)

--@ query-220 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'w rows unbounded preceding) from s window w as (order by a)' at line 1
select a, sum(a) over (w rows unbounded preceding) from s window w as (order by a)

--@ query-221 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '(where a > 1) from s' at line 1
select sum(a) filter (where a > 1) from s

--@ query-222 | ran | http
select a, group_concat(distinct b) from s group by a

--@ query-223 | ran | http
select a from s where a = 1 and b = 'one' or c > 1.0 and not d is null

--@ query-224 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '= (1, 2)' at line 1
select (1, 2) = (1, 2)

--@ query-225 | refused | http | 1716 Operation 'comparing rows' is not allowed.
select row(1, 2) = row(1, 2)

--@ query-226 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'sounds like 'one'' at line 1
select a from s where b sounds like 'one'

--@ query-227 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'member of ('["one"]')' at line 1
select a from s where b member of ('["one"]')

--@ query-228 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'interval' at line 1
select interval 1 day + d from s

--@ query-229 | ran | http
select 1 + + 1, 1 - - 1, 1 --1

--@ query-230 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '>> '$.k' from s' at line 1
select a ->> '$.k' from s

--@ query-231 | syntax | http | 1064 You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '> '$.k' from t' at line 1
select j -> '$.k' from t

--@ query-232 | ran | http
select case when 1 then 2 end end

--@ query-233 | ran | http
select a from s;

--@ query-234 | ran | http
drop table e
