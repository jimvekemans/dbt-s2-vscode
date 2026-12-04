select a.k, extra
from raw.left_feed a
join raw.right_feed b on b.k = a.k
