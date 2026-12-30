---
name: workspace-settings
description: MUST use when reading or changing workspace settings, or the settings.yaml file `wmill sync` keeps.
---

# Workspace settings

Everything an admin sets on the Workspace settings page is one document: a mapping of top-level
keys, the same layout as the `settings.yaml` file `wmill sync` keeps. Only a workspace admin can
read or change it.

## Applying a document

- A partial document changes only the keys it states; every key it omits is left as it is.
- Each key is replaced whole, so read its current value and send it back edited: a nested object
  given with one field replaces the stored object with that one field.
- A key set to `null` clears that setting; an on/off switch cleared this way reads as `false`.
- Each setting is written through the same path the settings page uses, with the same validation
  and audit log. The writes are not one transaction: when one fails the apply stops, and the
  error says what was already written.
- A dry run reports the changes, as `before` / `after` per key, without writing anything.
- `name` is never applied: rename a workspace on the settings page. `color` is applied only when
  set to a value, so `null` does not clear it.
- A key the server does not know is ignored and named in the warnings: check them, since a typo
  otherwise reads as "nothing to change".
- A setting this edition does not offer (Enterprise only) is refused, by the dry run too.

## Secrets

`webhook` (its URL usually carries the receiver's token) and `slack_oauth_client_secret` are the
secrets. A read shows `__SENSITIVE_AND_UNCHANGED__` in place
of a set secret; sending that placeholder back keeps the stored value. A value starting with
`$encrypted:` is decrypted with the workspace key, and one encrypted with another workspace's key
is left unchanged with a warning; any other value is taken as plaintext. Never
write a secret you were not given: keep the placeholder.

## Keys

| Key | Value |
|---|---|
| `auto_invite` | `{ enabled, mode: invite \| add, operator, instance_groups?, instance_groups_roles? }`. The instance groups are managed only when `instance_groups` is stated; clearing a group removes the members it added. |
| `error_handler` / `success_handler` | `{ path, extra_args?, muted_on_cancel?, muted_on_user_path?, muted_on_ui_runs? }`, `path` being `script/<path>` or `flow/<path>`. `muted_on_ui_runs` (error handler only) skips jobs started from the UI. |
| `error_handler_fallback_to_instance_alerts` | Report failures to the instance critical alert channels when no error handler is set. |
| `webhook` | URL POSTed a JSON event on every change to the workspace's items. |
| `ai_config` | Providers, default and completion models, custom prompts, `copilot_disabled`. |
| `large_file_storage` | Workspace object storage: `{ type, s3_resource_path \| azure_blob_resource_path \| gcs_resource_path, public_resource?, secondary_storage?, advanced_permissions? }`. |
| `git_sync` | `{ repositories: [...] }`, each with `git_repo_resource_path`, `script_path` and `settings` (include/exclude paths and types). Server-owned fields (webhook secrets, sync state, credentials) are never read nor written. |
| `datatable` | `{ datatables: { <name>: { database: { resource_type, resource_path } } } }`, both required: `resource_type: postgresql` with `resource_path` a Postgres resource's path, or `instance`, or `external_instance` (Enterprise only), with `resource_path` the name of a database a superadmin set up. A fork's entry can instead be `{ reference: { workspace_id, datatable } }`, pointing at its parent's data table; keep it as is. `main` is the one scripts use by default. Role permissions are `datatable_permissions`. |
| `datatable_permissions` | `{ <data table>: { default_role, roles: { <role>: [tenants] } } }`: who may connect to each data table as which role. Tenants are `u/<user>`, `g/<group>`, `f/<folder>` or `*`; `admin` is always a role, and `default_role: null` means no default. A data table the value omits is no longer under roles. Only a data table on a cluster Windmill manages can be. |
| `protection_rules` | `{ <rule name>: { rules: [...], bypass_groups: [...], bypass_users: [...], fork_role_mapping?: { <role here>: <role in its forks> }, bypassers?: [{ groups?: [...], users?: [...], kinds?: [...] }] } }`, rules among `DisableDirectDeployment`, `DisableWorkspaceForking`, `RestrictDeployToDeployers`, `RestrictAnonymousAppDeployment`, `RestrictPublicRunSharing`, `RestrictGuestAppDeployment`, `RequireIsolatedForks`, `RequireSso` (an account signing in with a password, other than a bypasser, cannot join, and no member can be switched to a password login; members already signing in with a password are not removed). `bypassers` replaces `bypass_groups` and `bypass_users` when some bypassers are limited to some kinds of item: a row with `kinds` lets its groups and users past `DisableDirectDeployment` and `RestrictDeployToDeployers` for those kinds only, and a row without `kinds` past every rule. The kinds are `schedule`, or a trigger kind (`http`, `websocket`, `postgres`, `kafka`, `nats`, `mqtt`, `amqp`, `sqs`, `gcp`, `azure`, `email`, `nextcloud`, `google`, `github`). A rule the value omits is deleted. The dev workspace lock is not listed and cannot be set here. |
| `ducklake` | `{ ducklakes: { <name>: { catalog, storage, ... } } }`. |
| `dbt_warehouses` | dbt warehouse connections. |
| `default_app` | Path of the app shown as the workspace home. |
| `default_scripts` | `{ order?, hidden?, default_script_content? }` for the script language picker. |
| `deploy_ui` | `{ include_path?, include_type? }`: what the deploy-to-workspace UI offers. |
| `role_overrides` | `{ <role>: { label?, capabilities, mcp?, hub?, workspace_only? } }`: the workspace's overrides of the instance's roles, and with `workspace_only: true` a role of this workspace only (Enterprise). A role the value omits loses its override. Overriding a role the instance does not define is refused. Edit operator rights in `role_overrides.operator`. `mcp` caps what the role's members may do through MCP: `{ access: follow_role \| read_run \| read_only \| runnables \| off, scripts?, flows?, instructions? }`, the paths and `instructions` only with `runnables`. `instructions` (at most 2000 characters) are appended to the server instructions the member's AI client receives. `hub` is what members of a role without code may use from the Hub, applied only to a role that composes or manages schedules or triggers: `all` (every integration at write) or `{ <Hub integration>: none \| read \| write }`, where the `*` key sets the level of every integration the list does not name, those the Hub adds later included (`all` is `{"*": "write"}`), and `none` excludes one under it. Left unset, the role follows the instance's setting; `{}` allows none, and so does leaving it unset at both levels. |
| `operator_settings` | Legacy view of the `operator` role, kept for older servers: page visibility flags (`runs`, `schedules`, `resources`, `variables`, `assets`, `audit_logs`, `groups`, `folders`, `workers`, `triggers`) and write rights (`manage_schedules`, `manage_triggers`, `builder_flows`, `builder_apps`). Not applied when the document also states `role_overrides`. |
| `mute_critical_alerts` | Mute the workspace's critical alerts. |
| `slack_team_id`, `slack_name` | Read only: set by connecting Slack on the settings page. |
| `slack_command_script` / `teams_command_script` | Script or flow handling the Slack / Teams command. |
| `slack_oauth_client_id` / `slack_oauth_client_secret` | The workspace's own Slack OAuth app. Clearing either removes both. |
| `public_app_execution_limit_per_minute` | Rate limit for public apps, `null` for none. |
| `guest_jwt_public_key`, `guest_jwt_jwks_url` | The key that signs guest JWTs for apps set to Guests. |
| `add_admins_and_developers_to_forks` | Add the workspace's admins and developers to each fork. |
| `post_fork_script` | `script/<path>` or `flow/<path>` each new fork runs in itself, with no arguments, as the group `g/post_fork_script`, once its data tables are copied. |
| `color` | Workspace color, `#rrggbb`. |

## From the command line

`wmill workspace get-settings` prints the document (`--encrypted` for secrets encrypted with the
workspace key, `--json` for JSON). `wmill workspace apply-settings <file>` applies a partial
document from a YAML or JSON file: it shows the changes and asks before writing (`--dry-run` to
only show them, `-y` to skip the question, `--replace` to clear what the file omits).

## In a synced repository

With `includeSettings: true` in `wmill.yaml`, `wmill sync pull` writes the document to
`settings.yaml`, secrets encrypted with the workspace key (plaintext only with `plainSecrets`), and
`wmill sync push` applies it. Unlike a partial apply, a push treats the file as the whole
document: a setting the file omits is cleared, except `operator_settings`, `role_overrides`, `color`, the auto-invite
instance groups, and the keys `ducklake`, `dbt_warehouses`, `deploy_ui`, `teams_command_script`,
`public_app_execution_limit_per_minute`, `guest_jwt_public_key`, `guest_jwt_jwks_url`,
`error_handler_fallback_to_instance_alerts`, `add_admins_and_developers_to_forks` and
`post_fork_script`, which are managed only when the file states them.
`datatable_permissions` is pushed only with `includeDatatablePermissions: true` (or
`--include-datatable-permissions`). A push ignores `protection_rules`: `protection-rules.yaml` and
`wmill protection-rules push` sync them.
