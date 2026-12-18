-- On the cloud, a route whose caller Windmill does not authenticate is served only from the
-- public app domain. The routes that exist now keep their main-host URL too.
ALTER TABLE http_trigger ADD COLUMN open_on_main_host BOOLEAN NOT NULL DEFAULT false;
UPDATE http_trigger SET open_on_main_host = true
WHERE authentication_method IN ('none', 'custom_script');
