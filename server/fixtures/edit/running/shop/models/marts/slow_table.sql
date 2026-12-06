{{ config(materialized='table') }}
select sleep(15) as slept
