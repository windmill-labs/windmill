-- Email of the signed-in account that answered; `approver` is a display name a link can set.
ALTER TABLE resume_job ADD COLUMN IF NOT EXISTS answered_by VARCHAR(255);
