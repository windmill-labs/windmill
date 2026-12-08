# Storage resources without credentials of their own

An S3 resource with no access key (or `auto`), an Azure Blob one with no account key, or a GCS one
with no service account key (`uses_ambient_credentials` in `windmill-object-store`) makes the
process that builds a client from it authenticate as itself: the default AWS chain (IRSA,
instance profile), the Azure managed or workload identity, the GCP metadata server.

## Who may use one

A route that builds a client from a resource the caller names goes through `get_s3_resource`
(`windmill-api/src/job_helpers_ee.rs`): the job helper file routes, dataset preview, and the app
file routes in `apps.rs`.

- **Cloud-hosted:** workspace admins only. The server's identity is the operator's, and workspace
  storage refuses such a resource outright (`check_workspace_storage_credentials`).
- **Self-hosted:** anyone who can read the resource.

## Why self-hosted has no rule

Any job can use the identity of the worker running it directly (instance metadata,
`AWS_*`/`AZURE_*` variables, a workload identity token file, DuckDB `credential_chain`), and in
most deployments (standalone, the Helm chart's shared service account) that is the server's
identity too. A rule on the server would refuse members the credentials their own scripts fetch
anyway, while an instance that set up keyless access meant its users to have it. Restrictions on
who may use the server's identity were tried and reverted for that reason: they broke members'
storage and protected nothing a script could not reach.

A cloud identity is protected by deployment instead: give one only to the processes and worker
groups that need it, control who may run jobs on those groups' tags, and keep general-purpose
workers without one (on AWS, no instance profile, or IMDSv2 with a hop limit of 1 so containers
cannot reach it). The same holds for Windmill's own uses of a worker's identity (volumes, etags of
cached S3 arguments, RDS IAM tokens, Azure workload identity for Postgres and MSSQL, Bedrock).
