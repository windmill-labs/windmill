-- The holder of a read lease on the volume: it may download, not write. Compared with
-- `leased_by`, so a lease taken by any other holder is never read-only.
ALTER TABLE volume ADD COLUMN IF NOT EXISTS read_lease_holder VARCHAR(255);
