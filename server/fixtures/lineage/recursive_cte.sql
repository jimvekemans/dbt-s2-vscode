with recursive tree as (
    select category_id, parent_id, category_name as path
    from raw.categories
    where parent_id is null
    union all
    select c.category_id, c.parent_id, concat(t.path, '/', c.category_name)
    from raw.categories c
    join tree t on t.category_id = c.parent_id
)
select category_id, path from tree
