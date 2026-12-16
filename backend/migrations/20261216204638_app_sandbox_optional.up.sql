-- Apps that exist when this runs may run without sandbox isolation; every app created later
-- runs isolated. The constant default marks existing rows without rewriting the table, and
-- the second statement makes new rows unmarked.
ALTER TABLE app ADD COLUMN IF NOT EXISTS sandbox_optional BOOLEAN NOT NULL DEFAULT true;
ALTER TABLE app ALTER COLUMN sandbox_optional SET DEFAULT false;
