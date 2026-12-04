select id, code from {{ ref('base_left') }}
option (interpreter_mode = llvm)
