-- Whether the holder of a volume's lease may write it; a read lease only downloads.
ALTER TABLE volume ADD COLUMN IF NOT EXISTS lease_writable BOOLEAN NOT NULL DEFAULT true;
