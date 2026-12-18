-- On the cloud, a route whose caller Windmill does not authenticate is served only from the
-- public app domain. The routes that exist now keep their main-host URL too.
ALTER TABLE http_trigger ADD COLUMN open_on_main_host BOOLEAN NOT NULL DEFAULT false;
UPDATE http_trigger SET open_on_main_host = true
WHERE authentication_method IN ('none', 'custom_script');
-- A restore inserts the trashed row as saved, so a missing key would be a NULL in the column.
UPDATE trashbin
SET item_data = jsonb_set(item_data, '{row,open_on_main_host}',
    to_jsonb(COALESCE(item_data #>> '{row,authentication_method}' IN ('none', 'custom_script'), false)))
WHERE item_data ->> 'table_name' = 'http_trigger' AND item_data ? 'row';
