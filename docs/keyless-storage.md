# Storage resources without credentials of their own

An S3 resource with no access key (or `auto`), an Azure Blob one with no account key, or a GCS one
with no service account key (`uses_ambient_credentials` in `windmill-object-store`) makes the
process that builds a client from it authenticate as itself: the default AWS chain (IRSA,
instance profile), the Azure managed or workload identity, the GCP metadata server.

## Who may use one

A route that builds a client from a resource the caller names goes through `get_s3_resource`
(`windmill-api/src/job_helpers_ee.rs`): the job helper file routes, dataset preview, and the app
file routes in `apps.rs`.

- **Cloud-hosted:** nobody. The server's identity is the operator's: `get_s3_resource` refuses
  such a resource by name, and every client built from a workspace's resource or storage
  (`build_object_store_client`, the S3 proxy's hand-signed requests, folder listing) refuses it
  again (`check_workspace_storage_credentials`).
- **Self-hosted:** anyone who can read the resource. That includes operators on a resource they
  wrote themselves: they cannot run code, but may use the server's identity on whatever storage
  endpoint it reaches. Accepted, since the endpoint rules below still apply to them.

## Where it may connect

Whoever writes the resource chooses its endpoint, so the endpoint, not the caller, is what keeps
the server's identity from being pointed somewhere it should not go
(`check_workspace_storage_credentials`, `build_object_store_client`):

- **S3:** the AWS SDK fetches the credentials on its own client, so data requests go through the
  same client as a resource with keys: public addresses and the networks
  `ALLOW_PRIVATE_OBJECT_STORAGE_ENDPOINTS` admits, never a metadata service. Requests signed by
  hand (the S3 proxy, folder listing) use `workspace_storage_http_client` for the same reason.
- **Azure:** the token comes from a link-local managed identity endpoint through the client's own
  connector, so the client keeps the server's network position, and the endpoint must instead be
  an https Azure Storage host: the token is a bearer token sent to it.
- **GCS:** no endpoint is taken from the resource; requests go to Google.

## Why self-hosted has no rule

Any job can use the identity of the worker running it directly (instance metadata,
`AWS_*`/`AZURE_*` variables, a workload identity token file, DuckDB `credential_chain`), and in
most deployments (standalone, the Helm chart's shared service account) that is the server's
identity too. A rule on the server would refuse members the credentials their own scripts fetch
anyway, while an instance that set up keyless access meant its users to have it. Restrictions on
who may use the server's identity were tried and reverted for that reason: they broke members'
storage and protected nothing a script could not reach.

That includes the instance object store: when it is configured without keys, workers read and
write it under their own identity (dependency caches, dbt state), so a job reaches every
workspace's objects there whether or not a named resource may.

A cloud identity is protected by deployment instead: give one only to the processes and worker
groups that need it, control who may run jobs on those groups' tags, and keep general-purpose
workers without one (on AWS, no instance profile, or IMDSv2 with a hop limit of 1 so containers
cannot reach it). The same holds for Windmill's own uses of a worker's identity (volumes, etags of
cached S3 arguments, RDS IAM tokens, Azure workload identity for Postgres and MSSQL, Bedrock).

An `azure_openai` or `azure_foundry` resource whose API key is `ms_entraid` follows the same rules
(`azure_ai_access_token` in `windmill-common/src/azure_workload_identity.rs`): refused on
cloud-hosted, and on self-hosted, where it needs Enterprise Edition, open to anyone who can read
or write such a resource. One selected in the AI settings also serves every member who may use the
workspace's AI, who needs no access to the resource itself. The bearer token is sent only to an
https host Azure itself runs, from the server and the workers alike. That host list is narrower
than `AZURE_HOST_SUFFIXES` in `windmill-ai`, which only picks request conventions and admits names
anyone can rent (`*.azure-api.net`, `*.cloudapp.azure.com`).
