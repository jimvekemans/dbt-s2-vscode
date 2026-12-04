-- Synthetic fixture for the M6.0 spike. Applied by hand through the container's own client.
create database if not exists dbt_s2_fixture;
use dbt_s2_fixture;

create table if not exists type_probe (
  id int not null,
  c_bool bool,
  c_bit bit(8),
  c_tinyint tinyint,
  c_tinyint_unsigned tinyint unsigned,
  c_smallint smallint,
  c_mediumint mediumint,
  c_int int,
  c_int_unsigned int unsigned,
  c_bigint bigint,
  c_bigint_unsigned bigint unsigned,
  c_float float,
  c_double double,
  c_decimal_9_2 decimal(9,2),
  c_decimal_18_4 decimal(18,4),
  c_decimal_38_8 decimal(38,8),
  c_decimal_65_30 decimal(65,30),
  c_date date,
  c_time time,
  c_time6 time(6),
  c_datetime datetime,
  c_datetime6 datetime(6),
  c_timestamp timestamp null,
  c_timestamp6 timestamp(6) null,
  c_year year,
  c_char char(3),
  c_varchar varchar(50),
  c_tinytext tinytext,
  c_text text,
  c_mediumtext mediumtext,
  c_longtext longtext,
  c_binary binary(4),
  c_varbinary varbinary(8),
  c_tinyblob tinyblob,
  c_blob blob,
  c_mediumblob mediumblob,
  c_longblob longblob,
  c_json json,
  c_bson bson,
  c_enum enum('a','b','c'),
  c_set set('x','y','z'),
  c_geographypoint geographypoint,
  c_vector vector(3),
  shard key (id)
);

delete from type_probe;

insert into type_probe (
  id, c_bool, c_bit, c_tinyint, c_tinyint_unsigned, c_smallint, c_mediumint, c_int, c_int_unsigned,
  c_bigint, c_bigint_unsigned, c_float, c_double, c_decimal_9_2, c_decimal_18_4, c_decimal_38_8,
  c_decimal_65_30, c_date, c_time, c_time6, c_datetime, c_datetime6, c_timestamp, c_timestamp6, c_year,
  c_char, c_varchar, c_tinytext, c_text, c_mediumtext, c_longtext, c_binary, c_varbinary, c_tinyblob,
  c_blob, c_mediumblob, c_longblob, c_json, c_bson, c_enum, c_set, c_geographypoint, c_vector
) values (
  1, true, b'10100101', -128, 255, -32768, -8388608, -2147483648, 4294967295,
  -9223372036854775808, 18446744073709551615, 3.25, 1.5e300, 1234567.89, 12345678901234.5678,
  123456789012345678901234567890.12345678,
  12345678901234567890123456789012345.123456789012345678901234567890,
  '2026-12-04', '23:59:58', '23:59:58.123456', '2026-12-04 10:14:03', '2026-12-04 10:14:03.123456',
  '2026-12-04 10:14:03', '2026-12-04 10:14:03.654321', 2026,
  'abc', 'hello, wörld ✓', 'tiny', rpad('', 10000, 'x'), rpad('', 3500, 'medium '), rpad('', 10000, 'long '),
  'abcd', 'wxyz', 'tinyblob', 'blob-bytes', 'mediumblob-bytes', 'longblob-bytes',
  '{"a": 1, "b": [true, null, "x"], "c": {"d": 2.5}}', '{"a": 1, "b": "x"}' :> bson, 'b', 'x,z',
  'POINT(4.35 50.85)', '[1.5, 2.5, 3.5]'
);

insert into type_probe (id) values (2);

insert into type_probe (
  id, c_bool, c_bit, c_tinyint, c_tinyint_unsigned, c_smallint, c_mediumint, c_int, c_int_unsigned,
  c_bigint, c_bigint_unsigned, c_float, c_double, c_decimal_9_2, c_decimal_18_4, c_decimal_38_8,
  c_decimal_65_30, c_date, c_time, c_time6, c_datetime, c_datetime6, c_timestamp, c_timestamp6, c_year,
  c_char, c_varchar, c_tinytext, c_text, c_mediumtext, c_longtext, c_binary, c_varbinary, c_tinyblob,
  c_blob, c_mediumblob, c_longblob, c_json, c_bson, c_enum, c_set, c_geographypoint, c_vector
) values (
  3, false, b'00000000', 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0,
  '1000-01-01', '00:00:00', '00:00:00.000000', '1000-01-01 00:00:00', '1000-01-01 00:00:00.000000',
  '1970-01-01 00:00:01', '1970-01-01 00:00:01.000000', 1901,
  '', '', '', '', '', '', '', '', '', '', '', '',
  '{}', '{}' :> bson, 'a', '', 'POINT(0 0)', '[0, 0, 0]'
);

create rowstore table if not exists type_probe_geography (
  id int not null primary key,
  c_geography geography
);
delete from type_probe_geography;
insert into type_probe_geography values
  (1, 'POLYGON((0 0, 0 1, 1 1, 1 0, 0 0))'),
  (2, null);

create table if not exists digits (d int not null);
delete from digits;
insert into digits values (0),(1),(2),(3),(4),(5),(6),(7),(8),(9);

create table if not exists customers (
  customer_id bigint not null,
  region varchar(20),
  signed_up date,
  shard key (customer_id)
);

create table if not exists orders (
  order_id bigint not null,
  customer_id bigint not null,
  amount decimal(18,2),
  ordered_at datetime(6),
  sort key (ordered_at),
  shard key (order_id)
);

delete from customers;
delete from orders;

insert into customers
select n, concat('region_', n % 7), date_add('2020-01-01', interval (n % 2000) day)
from (select 1 + a.d + 10 * b.d + 100 * c.d + 1000 * e.d + 10000 * f.d as n
      from digits a, digits b, digits c, digits e, digits f) g
where n <= 50000;

insert into orders
select n, 1 + (n * 7919) % 50000, (n % 100000) / 100, date_add('2024-01-01', interval n second)
from (select 1 + a.d + 10 * b.d + 100 * c.d + 1000 * e.d + 10000 * f.d + 100000 * h.d as n
      from digits a, digits b, digits c, digits e, digits f, digits h) g
where n <= 400000;

analyze table customers;
analyze table orders;

select 'type_probe' as t, count(*) as row_count from type_probe
union all select 'type_probe_geography', count(*) from type_probe_geography
union all select 'customers', count(*) from customers
union all select 'orders', count(*) from orders;
