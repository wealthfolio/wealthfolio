ALTER TABLE contribution_limits ADD COLUMN contribution_type TEXT
    CHECK (contribution_type IN ('employee', 'employer'));
