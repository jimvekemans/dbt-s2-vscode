-- The probe project's sources; run inside the oracle database.
drop table if exists probe_left;
drop table if exists probe_right;
drop table if exists probe_third;

create table probe_left (
    id bigint,
    code varchar(16),
    qty int,
    Price decimal(10, 2),
    Mixed_Name int,
    doc json,
    csv_list text,
    shard key (id)
);
create table probe_right (
    id bigint,
    left_id bigint,
    code varchar(16),
    label varchar(32),
    qty int,
    shard key (id)
);
create table probe_third (
    third_key bigint,
    Third_Note varchar(20),
    left_ref bigint,
    shard key (third_key)
);

insert into probe_left values
    (1, 'a', 2, 3.50, 7, '{"k": {"n": 1}, "s": "x", "arr": [1, 2]}', 'p,q'),
    (2, 'b', 5, 1.25, 8, '{"k": {"n": 2}, "s": "y", "arr": [3]}', 'r'),
    (3, 'a', 9, 2.00, 9, '{"k": {"n": 3}, "s": "z", "arr": []}', 's,t,u'),
    (4, 'b', 1, 4.00, 10, '{"k": {"n": 4}, "s": "w", "arr": [4, 5]}', '');
insert into probe_right values
    (10, 1, 'a', 'first', 2),
    (11, 2, 'c', 'second', 6),
    (12, 3, 'a', 'third', 9);
insert into probe_third values
    (100, 'n1', 1),
    (101, 'n2', 3);
