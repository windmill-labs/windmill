# Job network rules

Jobs share the network of the worker that runs them. Where a worker can reach more than jobs should
(a private subnet, a cloud metadata address), two environment variables limit what jobs may reach:

- `JOB_NETWORK_DENY`: comma-separated ranges jobs may not reach, e.g. `10.0.0.0/8,172.16.0.0/12`.
- `JOB_NETWORK_ALLOW`: exceptions, each `range`, `range:port` or `[v6 range]:port`. The nameservers
  of `/etc/resolv.conf` are always reachable on port 53, and loopback, where jobs find the Windmill
  API, on every port. Jobs of an agent worker call the server at its `BASE_INTERNAL_URL` instead: if
  that address is refused, add it, without a port where native TypeScript jobs run.

To allow only some addresses, refuse `0.0.0.0/0,::/0` and list them as exceptions. Installing
dependencies and language runtimes is held to the rules too, so include the registries jobs need.

Unset, nothing changes. Set them on workers and on API servers alike: servers also connect to
databases users configure (data tables, Postgres triggers).

## How it is enforced

- **Processes started for a job** (most languages, DuckDB, dbt, Ansible, crane, ssh) and the parser
  processes join a cgroup whose eBPF egress filter drops refused packets. The worker process stays
  outside. A refused TCP connection times out rather than failing at once.
- **Postgres connections Windmill opens** for a job, a data table or a trigger resolve the host,
  check every address and dial a checked one (`job_network::restrict_pg_config`, and
  `restrict_pg_cli` for `psql` and `pg_dump`).
- **Native TypeScript** isolates get the ranges as Deno's `deny_net`, which also checks resolved
  addresses. Exceptions limited to a port do not apply there, since a denial wins in Deno.

A new spawn that bypasses `start_child_process` must call `restrict_network`, and a new client that
connects from the worker to a user's host must go through `JobNetworkPolicy::resolve`.

## Requirements

Linux with cgroup v2, a writable cgroup filesystem and the right to load eBPF programs: in
Kubernetes or Docker, a privileged container. A worker that cannot install the filter, or finds a
malformed entry, refuses to start. A server only needs valid entries; without the privileges it logs
that its parser processes are not filtered.

## Limits

- MySQL, SQL Server, Oracle, BigQuery, Snowflake, GraphQL and AI steps, and any object storage the
  worker accesses for a job (SQL inputs, volumes, cache keys of S3 arguments), connect from the
  worker process and are not limited. Neither are an API server's other connections to what users
  configure: git repositories, object storage, non-Postgres triggers.
- HTTP request tracing for languages other than native TypeScript is off while rules are set, since
  its proxy would connect from the worker process.
- The filter sees a packet after local NAT. Where a service mesh sidecar redirects the pod's
  traffic, it sees the sidecar's address, and the rules do not hold. With host networking, a
  Kubernetes service is matched by its pods' addresses, not its own.
- The jobs' cgroup has no CPU or memory limit of its own. The container's still apply, but a runtime
  that sizes itself from its own cgroup (DuckDB's threads, a JVM's heap) may see the whole machine's.
- Docker jobs that use a Docker daemon run their containers outside the worker's cgroup.
- Keep job sandboxing (nsjail) on: an unsandboxed job running as root can leave the cgroup.
- With Windmill's own database in a refused range, data tables and Ducklake catalogs stored in it
  stop working, unless `JOB_NETWORK_ALLOW` names it.
