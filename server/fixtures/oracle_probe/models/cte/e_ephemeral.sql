{{ config(materialized='ephemeral') }}
select id, qty  *  2, code from {{ ref('base_left') }}
