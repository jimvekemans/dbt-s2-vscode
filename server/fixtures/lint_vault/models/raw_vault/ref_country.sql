select country_code, country_name from {{ source('raw', 'countries') }}
