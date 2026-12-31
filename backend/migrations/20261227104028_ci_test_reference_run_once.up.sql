-- A test declared with `test once:` runs once for all the items it names rather than once
-- per item. Every row of one test script carries the same value.
ALTER TABLE ci_test_reference ADD COLUMN run_once BOOLEAN NOT NULL DEFAULT false;
