# Storage resources without credentials of their own

An S3 resource with no access key (or `auto`), an Azure Blob one with no account key, or a GCS one
with no service account key (`uses_ambient_credentials` in `windmill-object-store`) makes the
process that builds a client from it authenticate as itself: the default AWS chain, the Azure
managed or workload identity, the GCP metadata server. Two processes can do that, so there are
two identities to protect.

## The server's identity

A route that builds a client from a resource the caller names goes through `get_s3_resource`
(`windmill-api/src/job_helpers_ee.rs`): the job helper file routes, dataset preview, and the app
file routes in `apps.rs`. For such a resource without credentials, `may_use_ambient_credentials`
admits:

- on a cloud-hosted instance, workspace admins only;
- otherwise workspace admins (unless `require_listing_for_workspace_admins` is on), superadmins,
  and any caller the resource was read for under their own ACL when an entry of the
  `trusted_keyless_storage_resources` instance setting (`windmill_common::keyless_storage`) names
  it: `<workspace_id>:<path glob>`, or `*` alone.

Who created or can write the resource plays no part, so listing a resource a member can edit lets
that member point the server's identity at whatever it reaches. The migration that introduced the
setting listed only what members could already use: resources whose creator, latest version and
folder were current admins', with no member but admins able to write them.

Workspace storage (primary, secondary, volume storage) is chosen by a workspace admin in the
workspace settings and is not subject to the list, and neither is the S3 proxy, which serves only
workspace storage. `POST /settings/test_object_storage_config` runs without credentials for a
superadmin only.

## The worker's identity

Not covered by the setting. A worker builds a client from a resource or workspace storage with
its own identity in these places, and nothing but `CLOUD_HOSTED` limits them:

| Path | Identity |
|---|---|
| `volume_ee.rs` `setup_volumes_sql_worker` | AWS chain, Azure MI/WI, GCP metadata |
| `windmill-worker/src/common.rs` `hash_args` → `get_etag_or_empty` (cached runs on S3 args) | same |
| `get_s3_resource_internal` `AzureWorkloadIdentity`, and `federatedTokenFile` read from the resource | Azure WI, any token file on disk |
| `PgDatabase::iam_auth_token` from `pg_executor.rs` and `duckdb_executor.rs` `apply_pg_iam_auth` | AWS chain, for the resource's host |
| `connect_with_workload_identity(trust_resource_host = true)`, `mssql_executor.rs` `ms_entraid` | Azure WI, for any host |
| `windmill-ai` `BedrockClient::from_env` from AI agent steps | AWS chain |

SQL `s3` result mode, `sql_s3_input.rs`, DuckDB and DuckLake storage and HTTP/agent worker volumes
go through the API with the job token, so the server's rule applies to them. Instance and worker
group storage (dependency caches, bundles, logs, dbt state, agent memory) is set by a superadmin.
On a worker group without sandboxing a script can reach the worker's identity directly (IMDS,
DuckDB `credential_chain`), so a worker-side rule only limits what Windmill does on its behalf.
