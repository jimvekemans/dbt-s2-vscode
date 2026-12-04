{{ config(materialized='view') }}
select
    l.code,
    `Mixed_Name`,
    PRICE,
    l.`csv_list`,
    upper(code),
    Upper( code ),
    qty+1,
    qty  *  Price,
    code :> varchar(10),
    cast(qty as char),
    'a literal',
    "double quoted",
    'it''s',
    42,
    1.50,
    -7,
    null,
    true,
    case when qty > 2 then 'big' else 'small' end,
    case
        when qty > 5 then 'huge'
        else 'tiny'
    end,
    (qty),
    ( qty + 2 ),
    -qty,
    +id,
    qty /* inline */ - 1,
    /* leading */ qty * 3,
    qty * 4 -- trailing
    ,
    concat(code, '-', qty),
    coalesce(Mixed_Name, 0) = 0
from {{ ref('base_left') }} as l
