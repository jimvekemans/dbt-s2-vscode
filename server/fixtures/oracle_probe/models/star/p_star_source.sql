-- A source's YAML order is not trusted, so only the names are compared here.
select * from {{ source('probe', 'probe_left') }}
