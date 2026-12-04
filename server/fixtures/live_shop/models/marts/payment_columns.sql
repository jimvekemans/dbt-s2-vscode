{%- set payments = source('shop', 'raw_payments') -%}
{%- set archive = api.Relation.create(database=payments.database, identifier='raw_payments_archive') -%}
select
    payment_id,
    paid_amount,
    {{ count_shared_columns(payments, archive) }} as columns_shared_with_archive
from {{ ref('stg_payments') }}
