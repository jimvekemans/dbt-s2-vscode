{{ config(materialized='view') }}
with lefts as (select id, code from {{ ref('base_left') }}),
thirds as (select left_ref, Third_Note from {{ ref('base_third') }})
select * from lefts join thirds on lefts.id = thirds.left_ref
