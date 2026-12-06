-- A workspace of its own: workspace dependency lookups are cached per workspace id in the
-- test process, which every test using `test-workspace` shares.
INSERT INTO workspace (id, name, owner) VALUES ('ci-test-batch-deps', 'ci-test-batch-deps', 'test-user');

INSERT INTO usr(workspace_id, email, username, is_admin, role) VALUES
	('ci-test-batch-deps', 'test@windmill.dev', 'test-user', true, 'Admin');

INSERT INTO workspace_key(workspace_id, kind, key) VALUES ('ci-test-batch-deps', 'cloud', 'test-key');

INSERT INTO workspace_settings (workspace_id) VALUES ('ci-test-batch-deps');

INSERT INTO group_ (workspace_id, name, summary, extra_perms) VALUES
	('ci-test-batch-deps', 'all', 'All users', '{}');
