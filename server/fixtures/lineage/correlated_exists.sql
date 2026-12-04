select a.account_id, a.opened_at
from raw.accounts a
where exists (
    select 1 from raw.payments p
    where p.account_id = a.account_id and p.amount > 0
)
