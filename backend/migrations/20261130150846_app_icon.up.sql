-- `icon` is the small descriptor the app list reads; an uploaded image lives apart in
-- `icon_image`, since reading any key of a jsonb value decompresses all of it.
ALTER TABLE app ADD COLUMN IF NOT EXISTS icon JSONB;
ALTER TABLE app ADD COLUMN IF NOT EXISTS icon_image TEXT;
