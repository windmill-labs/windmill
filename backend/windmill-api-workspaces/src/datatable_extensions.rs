/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! Copying a database that uses extensions.
//!
//! A copy is replayed as the target's own connection role, which can neither create an extension
//! only a superuser may create nor comment on one it does not own, and `pg_dump` writes both for
//! every extension. So the dump leaves extensions out, and the copy is given them first: by its
//! cluster's administrator when Windmill manages it, as it creates the database
//! ([`ExtensionPlan::database_extensions`]), by the target's role otherwise.
//!
//! The dump is an archive, and what of it is replayed is chosen entry by entry, by the source
//! object each entry is for ([`ExtensionPlan::skipped_entries`]).
//!
//! TimescaleDB keeps a hypertable's rows in chunk tables and bookkeeping of its own, which a replay
//! can neither write nor reproduce. The chunks are left out of the dump and each hypertable is made
//! one again in the copy. Its rows are streamed from the source between the dump's pre-data and
//! data sections, where pg_dump would load them: before the triggers that would fire on them and
//! the materialized views refreshed from them, and in the dump's own snapshot.

use std::collections::BTreeSet;
use std::io::Write;

use futures::{SinkExt, StreamExt};
use tokio_postgres::types::ToSql;
use windmill_common::error::{pg_error_message, Error, Result};
use windmill_common::{DatabaseExtension, PgDatabase, DB};

use crate::workspaces::{
    pg_dump_database, pg_import_dump, pg_restore_list, pg_restore_script, DumpFile, PgDumpOptions,
};

const TIMESCALEDB: &str = "timescaledb";
/// Where TimescaleDB keeps the relations it makes for itself, compressed chunks among them.
const TIMESCALEDB_INTERNAL: &str = "_timescaledb_internal";

/// What a copy of one database needs done about the extensions it uses.
#[derive(Default)]
pub(crate) struct ExtensionPlan {
    /// In creation order, so an extension comes after those it requires.
    extensions: Vec<DatabaseExtension>,
    /// Schemas holding an extension that the dump creates too. The copy needs them before its
    /// extensions, so they are made first, with their comments, and the dump's `CREATE SCHEMA` and
    /// `COMMENT ON SCHEMA` are not replayed: the copy's role may not own one it did not make.
    extension_schemas: Vec<String>,
    /// The source objects whose archive entries are not replayed, as `(catalog oid, object oid)`.
    skipped_entries: BTreeSet<(u32, u32)>,
    hypertables: Vec<Hypertable>,
    /// Every chunk of every hypertable, `"schema"."table"` as pg_dump patterns read them.
    chunks: Vec<String>,
    /// Continuous aggregates and the views built on them, quoted as `chunks`: the copy goes
    /// without them.
    left_out_views: Vec<String>,
    /// The tables a copy with data copies without rows, as `(schema, name)`.
    schema_only_tables: BTreeSet<(String, String)>,
    /// The data table's `schema_only_tables` patterns that match no table.
    unmatched_patterns: Vec<String>,
    /// With TimescaleDB, the session the hypertables and chunks were read in, and the snapshot it
    /// exported for the dump.
    snapshot: Option<(SnapshotSession, String)>,
}

struct Hypertable {
    schema: String,
    name: String,
    /// In dimension order: the first is the one `create_hypertable` takes.
    dimensions: Vec<Dimension>,
    /// The columns a `COPY` carries: every one but the generated, which the copy computes itself.
    columns: Vec<String>,
}

struct Dimension {
    column: String,
    time_interval: Option<String>,
    integer_interval: Option<i64>,
    num_partitions: Option<i16>,
    /// The function the column's values go through before they are partitioned, as each immutable
    /// overload taking the column's type or `anyelement`: the catalog names it without its
    /// argument, and which overload TimescaleDB accepts is left to it. Every name is qualified, as
    /// the copy resolves them after copying rows narrows its search path. Empty for TimescaleDB's
    /// own hash, whose schema depends on the extension's version.
    partitioning_funcs: Vec<String>,
}

impl Hypertable {
    fn relation(&self) -> String {
        format!("{}.{}", quote_ident(&self.schema), quote_ident(&self.name))
    }
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn source_err(dbname: &str) -> impl FnOnce(tokio_postgres::Error) -> Error + '_ {
    move |e| {
        Error::internal_err(format!(
            "Failed to read the extensions of database '{dbname}': {}",
            pg_error_message(&e)
        ))
    }
}

/// Read what copying `source` takes: its extensions and, with TimescaleDB, its hypertables.
/// Refuses, before anything is created, what a copy cannot carry.
pub(crate) async fn read_extension_plan(
    db: &DB,
    source: &PgDatabase,
    schema_only: bool,
    schema_only_tables: &[String],
) -> Result<ExtensionPlan> {
    let (client, connection) = source.connect(Some(db)).await?;
    let join_handle = tokio::spawn(async move { connection.await });
    let read = async {
        let mut plan = read_plan(&client, &source.dbname, schema_only).await?;
        if !schema_only {
            read_schema_only_tables(&client, &source.dbname, schema_only_tables, &mut plan).await?;
        }
        let hypertables: Vec<String> = if plan.uses_timescaledb() {
            client
                .query(
                    "SELECT format('%I.%I', hypertable_schema, hypertable_name)
                     FROM timescaledb_information.hypertables ORDER BY 1",
                    &[],
                )
                .await
                .map_err(source_err(&source.dbname))?
                .iter()
                .map(|row| row.get(0))
                .collect()
        } else {
            vec![]
        };
        Ok::<_, Error>((plan, hypertables))
    }
    .await;
    drop(client);
    windmill_common::shutdown_pg_connection(join_handle).await?;
    let (mut plan, hypertables) = read?;
    // The chunks to leave out are read in the snapshot the dump is then taken in: a chunk made in
    // between would otherwise be dumped as a table of its own, inheriting from its hypertable.
    if plan.uses_timescaledb() {
        let (snapshot, snapshot_id) = SnapshotSession::open(db, source, &hypertables).await?;
        let read = async {
            read_hypertables(&snapshot.client, &source.dbname, &mut plan).await?;
            // A chunk made between the lock `open` takes and its snapshot is in the snapshot but
            // not locked. Locking every chunk the snapshot sees fails on one dropped since, rather
            // than copying a hypertable without its rows.
            if !plan.chunks.is_empty() {
                snapshot
                    .client
                    .batch_execute(&format!(
                        "LOCK TABLE {} IN ACCESS SHARE MODE",
                        plan.chunks.join(", ")
                    ))
                    .await
                    .map_err(|e| {
                        Error::BadRequest(format!(
                            "A chunk of database '{}' was dropped while it was being copied, \
                             try again: {}",
                            source.dbname,
                            pg_error_message(&e)
                        ))
                    })?;
            }
            Ok::<_, Error>(())
        }
        .await;
        if let Err(e) = read {
            snapshot.close().await;
            return Err(e);
        }
        plan.snapshot = Some((snapshot, snapshot_id));
    }
    Ok(plan)
}

async fn read_plan(
    client: &tokio_postgres::Client,
    dbname: &str,
    schema_only: bool,
) -> Result<ExtensionPlan> {
    // An extension's schema is dumped unless it is Postgres's own, `public`, which every database
    // already has, or one an extension created as part of itself.
    let rows = client
        .query(
            "SELECT e.extname::text, n.nspname::text,
                    n.nspname NOT IN ('public', 'pg_catalog') AND NOT EXISTS (
                        SELECT 1 FROM pg_depend d
                        WHERE d.classid = 'pg_namespace'::regclass AND d.objid = n.oid
                          AND d.deptype = 'e'),
                    'pg_namespace'::regclass::oid, n.oid, obj_description(n.oid, 'pg_namespace')
             FROM pg_extension e JOIN pg_namespace n ON n.oid = e.extnamespace
             WHERE e.extname <> 'plpgsql'
             ORDER BY e.oid",
            &[],
        )
        .await
        .map_err(source_err(dbname))?;
    let mut plan = ExtensionPlan::default();
    let mut extension_schemas = BTreeSet::new();
    for row in rows {
        let dumped_schema = row.get::<_, bool>(2);
        if dumped_schema {
            extension_schemas.insert(row.get::<_, String>(1));
            plan.skipped_entries.insert((row.get(3), row.get(4)));
        }
        plan.extensions.push(DatabaseExtension {
            name: row.get(0),
            schema: row.get(1),
            schema_comment: if dumped_schema { row.get(5) } else { None },
        });
    }
    plan.extension_schemas = extension_schemas.into_iter().collect();

    if !schema_only {
        refuse_extension_rows(client, dbname).await?;
    }
    Ok(plan)
}

/// Refuse a copy with data of a database whose extensions' configuration tables hold rows of its
/// users, such as PostGIS's custom spatial references: leaving the extensions out of the dump
/// leaves those rows out too, and the copy's role could not write them anyway. TimescaleDB's are
/// its catalog, which the copy rebuilds.
async fn refuse_extension_rows(client: &tokio_postgres::Client, dbname: &str) -> Result<()> {
    // `extcondition` is the filter pg_dump applies to pick the rows that are the user's.
    let tables = client
        .query(
            "SELECT e.extname::text, c.oid::regclass::text, COALESCE(e.extcondition[i], '')
             FROM pg_extension e
             CROSS JOIN LATERAL generate_subscripts(e.extconfig, 1) AS i
             JOIN pg_class c ON c.oid = e.extconfig[i]
             WHERE c.relkind = 'r' AND e.extname <> $1
             ORDER BY 1, 2",
            &[&TIMESCALEDB],
        )
        .await
        .map_err(source_err(dbname))?;
    let mut holding = vec![];
    for table in tables {
        let (extension, relation, condition): (String, String, String) =
            (table.get(0), table.get(1), table.get(2));
        let has_rows: bool = client
            .query_one(
                &format!("SELECT EXISTS (SELECT 1 FROM {relation} {condition})"),
                &[],
            )
            .await
            .map_err(source_err(dbname))?
            .get(0);
        if has_rows {
            holding.push(format!("{relation} of {extension}"));
        }
    }
    if !holding.is_empty() {
        return Err(Error::BadRequest(format!(
            "Database '{dbname}' has rows of its own in tables of its extensions ({}), which a \
             copy with data cannot carry: copy its schema only",
            holding.join(", ")
        )));
    }
    Ok(())
}

/// Resolve the `schema_only_tables` patterns of the data table being copied to the tables they
/// match, so each table's rows and each hypertable's are left out by the same decision.
async fn read_schema_only_tables(
    client: &tokio_postgres::Client,
    dbname: &str,
    patterns: &[String],
    plan: &mut ExtensionPlan,
) -> Result<()> {
    if patterns.is_empty() {
        return Ok(());
    }
    let (schemas, names): (Vec<String>, Vec<String>) = patterns
        .iter()
        .map(|p| windmill_common::workspaces::schema_only_table_like(p))
        .unzip();
    // `_wm_migrations` never matches: in a copy with data its rows are what tells the copy which
    // migrations its schema already has.
    let rows = client
        .query(
            "SELECT p.i, n.nspname::text, c.relname::text, c.oid
             FROM unnest($1::text[], $2::text[]) WITH ORDINALITY AS p(schema_like, name_like, i)
             LEFT JOIN (pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace)
               ON c.relkind IN ('r', 'p', 'm')
              AND n.nspname NOT IN ('pg_catalog', 'information_schema', $3)
              AND n.nspname NOT LIKE 'pg\\_%'
              AND c.relname <> '_wm_migrations'
              AND n.nspname LIKE p.schema_like AND c.relname LIKE p.name_like
             ORDER BY 1, 2, 3",
            &[&schemas, &names, &TIMESCALEDB_INTERNAL],
        )
        .await
        .map_err(source_err(dbname))?;
    let mut oids: Vec<u32> = vec![];
    for row in rows {
        let i: i64 = row.get(0);
        match (
            row.get::<_, Option<String>>(1),
            row.get::<_, Option<String>>(2),
        ) {
            (Some(schema), Some(name)) => {
                plan.schema_only_tables.insert((schema, name));
                oids.push(row.get(3));
            }
            _ => plan
                .unmatched_patterns
                .push(patterns[i as usize - 1].clone()),
        }
    }

    // A foreign key checks the rows already there when post-data adds it, so a table copied with
    // its rows cannot reference one copied without. The partitions and chunks of a matched table
    // are copied without rows too.
    let references: Vec<String> = client
        .query(
            "WITH RECURSIVE emptied(oid) AS (
                 SELECT unnest($1::oid[])
                 UNION
                 SELECT i.inhrelid FROM pg_inherits i JOIN emptied e ON i.inhparent = e.oid
             )
             SELECT DISTINCT format(
                 '%s references %s',
                 COALESCE(pg_partition_root(k.conrelid), k.conrelid::regclass),
                 COALESCE(pg_partition_root(k.confrelid), k.confrelid::regclass))
             FROM pg_constraint k
             WHERE k.contype = 'f'
               AND k.confrelid IN (SELECT oid FROM emptied)
               AND k.conrelid NOT IN (SELECT oid FROM emptied)
               AND k.conrelid NOT IN (
                   SELECT c.oid FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
                   WHERE n.nspname = $2)
             ORDER BY 1",
            &[&oids, &TIMESCALEDB_INTERNAL],
        )
        .await
        .map_err(source_err(dbname))?
        .iter()
        .map(|row| row.get(0))
        .collect();
    if !references.is_empty() {
        return Err(Error::BadRequest(format!(
            "Database '{dbname}' has tables copied with their rows that reference tables its \
             schema_only_tables leave empty ({}): add the referencing tables to the patterns too",
            references.join(", ")
        )));
    }
    Ok(())
}

async fn read_hypertables(
    client: &tokio_postgres::Client,
    dbname: &str,
    plan: &mut ExtensionPlan,
) -> Result<()> {
    // A continuous aggregate's view reads a materialization hypertable in `_timescaledb_internal`,
    // which the dump leaves out, so its definition would fail to replay. It is left out with every
    // view built on it, and the copy has none of them.
    let left_out = client
        .query(
            "WITH RECURSIVE dependent(oid) AS (
                 SELECT format('%I.%I', view_schema, view_name)::regclass::oid
                 FROM timescaledb_information.continuous_aggregates
                 UNION
                 SELECT r.ev_class FROM dependent
                 JOIN pg_depend d ON d.refclassid = 'pg_class'::regclass AND d.refobjid = dependent.oid
                 JOIN pg_rewrite r ON d.classid = 'pg_rewrite'::regclass AND r.oid = d.objid
                 WHERE r.ev_class <> dependent.oid
             )
             SELECT n.nspname::text, c.relname::text, c.oid
             FROM dependent
             JOIN pg_class c ON c.oid = dependent.oid
             JOIN pg_namespace n ON n.oid = c.relnamespace
             ORDER BY 1, 2",
            &[],
        )
        .await
        .map_err(source_err(dbname))?;
    // The internal views of an aggregate built on another one are among them, already left out
    // with `_timescaledb_internal`.
    plan.left_out_views = left_out
        .iter()
        .filter(|row| row.get::<_, &str>(0) != TIMESCALEDB_INTERNAL)
        .map(|row| {
            format!(
                "{}.{}",
                quote_ident(row.get::<_, &str>(0)),
                quote_ident(row.get::<_, &str>(1))
            )
        })
        .collect();
    // Anything else built on them, such as a function reading one or returning its row type, would
    // be dumped and fail to replay without them.
    let oids: Vec<u32> = left_out.iter().map(|row| row.get(2)).collect();
    let dependents: Vec<String> = client
        .query(
            "SELECT DISTINCT pg_describe_object(d.classid, d.objid, d.objsubid)
             FROM pg_depend d
             WHERE d.deptype = 'n'
               AND (d.refclassid = 'pg_class'::regclass AND d.refobjid = ANY($1)
                    OR d.refclassid = 'pg_type'::regclass AND d.refobjid IN (
                        SELECT reltype FROM pg_class WHERE oid = ANY($1)))
               AND NOT (d.classid = 'pg_rewrite'::regclass AND EXISTS (
                   SELECT 1 FROM pg_rewrite r WHERE r.oid = d.objid AND r.ev_class = ANY($1)))
             ORDER BY 1",
            &[&oids],
        )
        .await
        .map_err(source_err(dbname))?
        .iter()
        .map(|row| row.get(0))
        .collect();
    if !dependents.is_empty() {
        return Err(Error::BadRequest(format!(
            "Database '{dbname}' has objects built on TimescaleDB continuous aggregates, which a \
             copy leaves out: {}",
            dependents.join(", ")
        )));
    }

    // A chunk inherits from its hypertable, internal compressed ones included, in every
    // TimescaleDB version, while its catalog's columns differ between them.
    plan.chunks = client
        .query(
            "SELECT n.nspname::text, c.relname::text
             FROM pg_inherits i
             JOIN pg_class c ON c.oid = i.inhrelid
             JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE i.inhparent IN (
                 SELECT format('%I.%I', schema_name, table_name)::regclass
                 FROM _timescaledb_catalog.hypertable)
             ORDER BY 1, 2",
            &[],
        )
        .await
        .map_err(source_err(dbname))?
        .iter()
        .map(|row| {
            format!(
                "{}.{}",
                quote_ident(row.get::<_, &str>(0)),
                quote_ident(row.get::<_, &str>(1))
            )
        })
        .collect();

    // `dimensions` lists the materialization hypertables of continuous aggregates too, which
    // `hypertables` does not.
    let rows = client
        .query(
            "SELECT d.hypertable_schema::text, d.hypertable_name::text, d.column_name::text,
                    d.time_interval::text, d.integer_interval::bigint, d.num_partitions::smallint,
                    (SELECT array_agg(
                         format('%I.%I(%I.%I)', n.nspname, p.proname, tn.nspname, t.typname)
                         ORDER BY p.proargtypes[0] = c.column_type DESC)
                     FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace
                     JOIN pg_type t ON t.oid = p.proargtypes[0]
                     JOIN pg_namespace tn ON tn.oid = t.typnamespace
                     WHERE n.nspname = c.partitioning_func_schema
                       AND p.proname = c.partitioning_func
                       AND p.pronargs = 1
                       AND p.proargtypes[0] IN (c.column_type, 'anyelement'::regtype)
                       AND p.provolatile = 'i'
                       AND NOT (p.proname = 'get_partition_hash'
                                AND n.nspname IN ('_timescaledb_internal', '_timescaledb_functions')))
             FROM timescaledb_information.dimensions d
             JOIN timescaledb_information.hypertables h
               ON h.hypertable_schema = d.hypertable_schema
              AND h.hypertable_name = d.hypertable_name
             JOIN _timescaledb_catalog.hypertable t
               ON t.schema_name = d.hypertable_schema AND t.table_name = d.hypertable_name
             JOIN _timescaledb_catalog.dimension c
               ON c.hypertable_id = t.id AND c.column_name = d.column_name
             ORDER BY d.hypertable_schema, d.hypertable_name, d.dimension_number",
            &[],
        )
        .await
        .map_err(source_err(dbname))?;
    for row in rows {
        let (schema, name): (String, String) = (row.get(0), row.get(1));
        let dimension = Dimension {
            column: row.get(2),
            time_interval: row.get(3),
            integer_interval: row.get(4),
            num_partitions: row.get(5),
            partitioning_funcs: row.get::<_, Option<Vec<String>>>(6).unwrap_or_default(),
        };
        match plan.hypertables.last_mut() {
            Some(last) if last.schema == schema && last.name == name => {
                last.dimensions.push(dimension)
            }
            _ => plan.hypertables.push(Hypertable {
                schema,
                name,
                dimensions: vec![dimension],
                columns: vec![],
            }),
        }
    }

    for hypertable in &mut plan.hypertables {
        hypertable.columns = client
            .query(
                "SELECT attname::text FROM pg_attribute
                 WHERE attrelid = $1::text::regclass AND attnum > 0 AND NOT attisdropped
                   AND attgenerated = ''
                 ORDER BY attnum",
                &[&hypertable.relation()],
            )
            .await
            .map_err(source_err(dbname))?
            .iter()
            .map(|row| row.get(0))
            .collect();
    }

    // `ts_insert_blocker`, the trigger older TimescaleDB versions put on a hypertable, is made by
    // `create_hypertable` again: the dump's would already exist.
    let blockers = client
        .query(
            "SELECT 'pg_trigger'::regclass::oid, t.oid FROM pg_trigger t
             WHERE t.tgname = 'ts_insert_blocker' AND NOT t.tgisinternal
               AND t.tgrelid IN (
                   SELECT format('%I.%I', hypertable_schema, hypertable_name)::regclass
                   FROM timescaledb_information.hypertables)",
            &[],
        )
        .await
        .map_err(source_err(dbname))?;
    plan.skipped_entries
        .extend(blockers.iter().map(|row| (row.get(0), row.get(1))));
    Ok(())
}

/// A dump of a source, made by [`ExtensionPlan::dump`] and replayed by
/// [`ExtensionPlan::restore`].
pub(crate) enum PlannedDump {
    Whole(DumpFile),
    /// A copy with data of hypertables, whose rows load between `pre_data` and `data` through
    /// `snapshot`, the session whose snapshot the dump was taken in.
    Sections {
        pre_data: DumpFile,
        data: DumpFile,
        post_data: DumpFile,
        snapshot: SnapshotSession,
    },
}

/// A session holding open the transaction whose snapshot a dump was taken in.
pub(crate) struct SnapshotSession {
    client: tokio_postgres::Client,
    join_handle: tokio::task::JoinHandle<std::result::Result<(), tokio_postgres::Error>>,
}

impl SnapshotSession {
    /// `hypertables` are quoted qualified names, locked with their chunks before the snapshot is
    /// taken and until the session closes: a chunk dropped meanwhile, by a retention policy say,
    /// takes its rows with it even from a snapshot that still sees them.
    async fn open(db: &DB, source: &PgDatabase, hypertables: &[String]) -> Result<(Self, String)> {
        let (client, connection) = source.connect(Some(db)).await?;
        let join_handle = tokio::spawn(async move { connection.await });
        let session = Self { client, join_handle };
        let snapshot = async {
            // The plan's intervals are read as text and handed back to TimescaleDB on the copy.
            session
                .client
                .batch_execute(
                    "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;
                     SET LOCAL IntervalStyle = 'postgres'",
                )
                .await?;
            if !hypertables.is_empty() {
                // Before any query, which would take the snapshot.
                session
                    .client
                    .batch_execute(&format!(
                        "LOCK TABLE {} IN ACCESS SHARE MODE",
                        hypertables.join(", ")
                    ))
                    .await?;
            }
            Ok::<String, tokio_postgres::Error>(
                session
                    .client
                    .query_one("SELECT pg_export_snapshot()", &[])
                    .await?
                    .get(0),
            )
        }
        .await;
        match snapshot {
            Ok(snapshot) => Ok((session, snapshot)),
            Err(e) => {
                session.close().await;
                Err(Error::internal_err(format!(
                    "Failed to take a snapshot of database '{}': {}",
                    source.dbname,
                    pg_error_message(&e)
                )))
            }
        }
    }

    async fn close(self) {
        drop(self.client);
        if let Err(e) = windmill_common::shutdown_pg_connection(self.join_handle).await {
            tracing::warn!("Closing a snapshot session: {e}");
        }
    }
}

impl ExtensionPlan {
    fn uses_timescaledb(&self) -> bool {
        self.extensions.iter().any(|e| e.name == TIMESCALEDB)
    }

    /// The extensions a database made to be this copy is created with, on a cluster Windmill
    /// manages, by its administrator.
    pub(crate) fn database_extensions(&self) -> Vec<DatabaseExtension> {
        self.extensions.clone()
    }

    /// The `--filter` lines leaving out what the copy gets otherwise: every extension, and every
    /// relation TimescaleDB makes for itself. Dependents go with them, which leaving their archive
    /// entries out of the replay would not do.
    fn filter_lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self
            .extensions
            .iter()
            .map(|e| format!("exclude extension {}", quote_ident(&e.name)))
            .collect();
        if self.uses_timescaledb() {
            lines.push(format!(
                "exclude schema {}",
                quote_ident(TIMESCALEDB_INTERNAL)
            ));
        }
        lines.extend(
            self.chunks
                .iter()
                .chain(&self.left_out_views)
                .map(|relation| format!("exclude table {relation}")),
        );
        // With its partitions' rows: a partition is matched by its own name, not its parent's.
        lines.extend(self.schema_only_tables.iter().map(|(schema, name)| {
            format!(
                "exclude table_data_and_children {}.{}",
                quote_ident(schema),
                quote_ident(name)
            )
        }));
        lines
    }

    /// What the copy goes without, for whoever asked for it to be told.
    pub(crate) fn warnings(&self) -> Vec<String> {
        let mut warnings = vec![];
        if !self.left_out_views.is_empty() {
            warnings.push(format!(
                "Not copied: TimescaleDB continuous aggregates and the views built on them ({})",
                self.left_out_views.join(", ")
            ));
        }
        if !self.unmatched_patterns.is_empty() {
            warnings.push(format!(
                "Schema-only table patterns matching no table: {}",
                self.unmatched_patterns.join(", ")
            ));
        }
        warnings
    }

    /// Dump `source`, the database this plan was read from, in the snapshot it was read in when it
    /// has one. `no_acl` as in [`PgDumpOptions`]; ownership never carries over, as the restore runs
    /// as the target's connection user.
    pub(crate) async fn dump(
        &mut self,
        source: &PgDatabase,
        schema_only: bool,
        no_acl: bool,
    ) -> Result<PlannedDump> {
        let filter = write_lines(&self.filter_lines())?;
        let (snapshot, snapshot_id) = match self.snapshot.take() {
            Some((session, id)) => (Some(session), Some(id)),
            None => (None, None),
        };
        let archive = pg_dump_database(
            source,
            PgDumpOptions {
                schema_only,
                archive: true,
                filter: filter.as_ref().map(|f| f.path.as_path()),
                snapshot: snapshot_id.as_deref(),
                ..Default::default()
            },
        )
        .await;
        let sectioned = !schema_only && !self.hypertables.is_empty();
        let snapshot = match (snapshot, sectioned) {
            (Some(snapshot), true) => snapshot,
            (snapshot, _) => {
                if let Some(snapshot) = snapshot {
                    snapshot.close().await;
                }
                if sectioned {
                    return Err(Error::internal_err(
                        "the hypertables of a copy were read outside a snapshot",
                    ));
                }
                let archive = archive?;
                let list = self.restore_list(&archive).await?;
                let list = list.as_ref().map(|l| l.path.as_path());
                return Ok(PlannedDump::Whole(
                    pg_restore_script(&archive, None, list, true, no_acl).await?,
                ));
            }
        };
        let sections = async {
            let archive = archive?;
            let list = self.restore_list(&archive).await?;
            let list = list.as_ref().map(|l| l.path.as_path());
            Ok::<_, Error>((
                pg_restore_script(&archive, Some("pre-data"), list, true, no_acl).await?,
                pg_restore_script(&archive, Some("data"), list, true, no_acl).await?,
                pg_restore_script(&archive, Some("post-data"), list, true, no_acl).await?,
            ))
        }
        .await;
        match sections {
            Ok((pre_data, data, post_data)) => {
                Ok(PlannedDump::Sections { pre_data, data, post_data, snapshot })
            }
            Err(e) => {
                snapshot.close().await;
                Err(e)
            }
        }
    }

    /// The `--use-list` file replaying every entry of `archive` but the skipped ones, when any is.
    async fn restore_list(&self, archive: &DumpFile) -> Result<Option<DumpFile>> {
        if self.skipped_entries.is_empty() && self.extension_schemas.is_empty() {
            return Ok(None);
        }
        let listing = pg_restore_list(archive).await?;
        let kept = skip_entries(&listing, &self.skipped_entries, &self.extension_schemas);
        write_lines(&[kept])
    }

    /// Replay `dump` into `target`: its extensions first, which its role creates when it lacks
    /// one, then the dump, with each hypertable made one again and, in a copy with data, its rows
    /// loaded where pg_dump would load them. A copy with data of hypertables replays in several
    /// transactions, so one that fails part way leaves `target` partly filled.
    ///
    /// Authorization: none. Callers MUST have authorized writing to `target`.
    pub(crate) async fn restore(
        &self,
        db: &DB,
        dump: PlannedDump,
        target: &PgDatabase,
    ) -> Result<()> {
        match dump {
            PlannedDump::Whole(script) => {
                self.prepare_target(db, target).await?;
                pg_import_dump(target, &script).await?;
                self.make_hypertables(db, target, None).await
            }
            PlannedDump::Sections { pre_data, data, post_data, snapshot } => {
                let restored = async {
                    self.prepare_target(db, target).await?;
                    pg_import_dump(target, &pre_data).await?;
                    self.make_hypertables(db, target, Some(&snapshot.client))
                        .await?;
                    pg_import_dump(target, &data).await?;
                    self.drop_only_on_hypertables(&post_data).await?;
                    pg_import_dump(target, &post_data).await
                }
                .await;
                snapshot.close().await;
                restored
            }
        }
    }

    /// TimescaleDB refuses `ALTER TABLE ONLY` on a hypertable, which the post-data section,
    /// replayed once they are hypertables, adds constraints with. Without `ONLY` the constraint
    /// goes on the hypertable, and TimescaleDB gives each chunk its own.
    async fn drop_only_on_hypertables(&self, post_data: &DumpFile) -> Result<()> {
        let io_err =
            |e: std::io::Error| Error::internal_err(format!("Failed to patch dump file: {e}"));
        let text = tokio::fs::read_to_string(&post_data.path)
            .await
            .map_err(io_err)?;
        let hypertables: BTreeSet<(&str, &str)> = self
            .hypertables
            .iter()
            .map(|h| (h.schema.as_str(), h.name.as_str()))
            .collect();
        let mut patched = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            let only_on_hypertable = line
                .trim_end()
                .strip_prefix("ALTER TABLE ONLY ")
                .and_then(parse_qualified)
                .is_some_and(|(schema, name)| hypertables.contains(&(&schema, &name)));
            if only_on_hypertable {
                patched.push_str(&line.replacen("ALTER TABLE ONLY ", "ALTER TABLE ", 1));
            } else {
                patched.push_str(line);
            }
        }
        tokio::fs::write(&post_data.path, patched)
            .await
            .map_err(io_err)
    }

    /// Give `target`, as its own role, the schemas extensions live in and the extensions it lacks.
    /// A database made from a template, or by a cluster administrator, may have them already.
    async fn prepare_target(&self, db: &DB, target: &PgDatabase) -> Result<()> {
        if self.extensions.is_empty() {
            return Ok(());
        }
        let (client, connection) = target.connect(Some(db)).await?;
        let join_handle = tokio::spawn(async move { connection.await });
        let prepared = self.prepare_on(&client, target).await;
        drop(client);
        windmill_common::shutdown_pg_connection(join_handle).await?;
        prepared
    }

    async fn prepare_on(&self, client: &tokio_postgres::Client, target: &PgDatabase) -> Result<()> {
        let target_err = |e: tokio_postgres::Error| {
            Error::internal_err(format!(
                "Failed to prepare database '{}' for a copy: {}",
                target.dbname,
                pg_error_message(&e)
            ))
        };
        for schema in &self.extension_schemas {
            client
                .batch_execute(&format!(
                    "CREATE SCHEMA IF NOT EXISTS {}",
                    quote_ident(schema)
                ))
                .await
                .map_err(target_err)?;
        }
        // The replay leaves these to the copy, as a cluster administrator may have set them. The
        // server quotes the comment, so no `standard_conforming_strings` lets it end the literal.
        for extension in &self.extensions {
            let Some(comment) = &extension.schema_comment else {
                continue;
            };
            let statement: Option<String> = client
                .query_opt(
                    "SELECT format('COMMENT ON SCHEMA %I IS %L', $1::text, $2::text)
                     FROM pg_namespace
                     WHERE nspname = $1::text
                       AND obj_description(oid, 'pg_namespace') IS DISTINCT FROM $2::text",
                    &[&extension.schema, comment],
                )
                .await
                .map_err(target_err)?
                .map(|row| row.get(0));
            let Some(statement) = statement else {
                continue;
            };
            // A schema the database already had can be another role's: the copy goes without the
            // comment rather than not at all.
            if let Err(e) = client.batch_execute(&statement).await {
                tracing::warn!(
                    "Not copying the comment on schema '{}' to '{}': {}",
                    extension.schema,
                    target.dbname,
                    pg_error_message(&e)
                );
            }
        }
        // Creating an extension the database has would still need the rights to.
        let present: BTreeSet<String> = client
            .query("SELECT extname::text FROM pg_extension", &[])
            .await
            .map_err(target_err)?
            .iter()
            .map(|row| row.get(0))
            .collect();
        for extension in self
            .extensions
            .iter()
            .filter(|e| !present.contains(&e.name))
        {
            client
                .batch_execute(&format!(
                    "CREATE EXTENSION IF NOT EXISTS {} WITH SCHEMA {} CASCADE",
                    quote_ident(&extension.name),
                    quote_ident(&extension.schema)
                ))
                .await
                .map_err(|e| {
                    Error::BadRequest(format!(
                        "The copy needs extension '{}', which its database does not have and \
                         role '{}' may not create: {}. Install the extension in the server's \
                         template1 database, which new databases are made from, or let the role \
                         create it.",
                        extension.name,
                        target.login_name(),
                        pg_error_message(&e).trim_end_matches('.')
                    ))
                })?;
        }
        Ok(())
    }

    /// Make each hypertable of the source one again in `target`, streaming its rows from `rows`
    /// when given. A hypertable `target` already has is left as it is.
    async fn make_hypertables(
        &self,
        db: &DB,
        target: &PgDatabase,
        rows: Option<&tokio_postgres::Client>,
    ) -> Result<()> {
        if self.hypertables.is_empty() {
            return Ok(());
        }
        let (mut client, connection) = target.connect(Some(db)).await?;
        let join_handle = tokio::spawn(async move { connection.await });
        let result = self.make_hypertables_on(&mut client, rows).await;
        drop(client);
        windmill_common::shutdown_pg_connection(join_handle).await?;
        result.map_err(|e| {
            Error::internal_err(format!(
                "Failed to restore the hypertables of the copy '{}': {e}",
                target.dbname
            ))
        })
    }

    async fn make_hypertables_on(
        &self,
        target: &mut tokio_postgres::Client,
        rows: Option<&tokio_postgres::Client>,
    ) -> std::result::Result<(), String> {
        let pg = |e: tokio_postgres::Error| pg_error_message(&e);
        // Qualified: copying rows narrows the search path for the rest of the transaction.
        let timescaledb = self
            .extensions
            .iter()
            .find(|e| e.name == TIMESCALEDB)
            .map(|e| quote_ident(&e.schema))
            .ok_or("hypertables without TimescaleDB")?;
        let tx = target.transaction().await.map_err(pg)?;
        for hypertable in &self.hypertables {
            let relation = hypertable.relation();
            let exists: bool = tx
                .query_one(
                    "SELECT EXISTS (SELECT 1 FROM timescaledb_information.hypertables
                     WHERE hypertable_schema = $1 AND hypertable_name = $2)",
                    &[&hypertable.schema, &hypertable.name],
                )
                .await
                .map_err(pg)?
                .get(0);
            if exists {
                continue;
            }
            for (i, dimension) in hypertable.dimensions.iter().enumerate() {
                // The replay makes the source's indexes, the default ones among them.
                let (function, extra) = if i == 0 {
                    ("create_hypertable", ", create_default_indexes => false")
                } else {
                    ("add_dimension", "")
                };
                let partitions = dimension.num_partitions.map(i32::from);
                let (argument, value): (&str, Option<&(dyn ToSql + Sync)>) = match (
                    &dimension.time_interval,
                    &dimension.integer_interval,
                    &partitions,
                ) {
                    (Some(interval), _, _) => (
                        ", chunk_time_interval => $3::text::interval",
                        Some(interval),
                    ),
                    (None, Some(interval), _) => {
                        (", chunk_time_interval => $3::bigint", Some(interval))
                    }
                    (None, None, Some(partitions)) => {
                        (", number_partitions => $3::int", Some(partitions))
                    }
                    (None, None, None) => ("", None),
                };
                let mut params: Vec<&(dyn ToSql + Sync)> = vec![&relation, &dimension.column];
                params.extend(value);
                let call = |partitioning: &str| {
                    format!(
                        "SELECT {timescaledb}.{function}($1::text::regclass, \
                         $2::text::name{argument}{partitioning}{extra})"
                    )
                };
                if dimension.partitioning_funcs.is_empty() {
                    tx.execute(&call(""), &params)
                        .await
                        .map_err(|e| format!("{relation}: {}", pg_error_message(&e)))?;
                    continue;
                }
                // A column TimescaleDB cannot partition by itself, such as a time inside a jsonb,
                // goes through its function. Each overload is tried until TimescaleDB takes one.
                // `create_hypertable` names the first dimension's apart.
                let partitioning = format!(
                    ", {}partitioning_func => ${}::text::regprocedure::oid::regproc",
                    if i == 0 { "time_" } else { "" },
                    params.len() + 1
                );
                let mut refused = None;
                for func in &dimension.partitioning_funcs {
                    let mut with_func = params.clone();
                    with_func.push(func);
                    tx.batch_execute("SAVEPOINT partitioning")
                        .await
                        .map_err(pg)?;
                    match tx.execute(&call(&partitioning), &with_func).await {
                        Ok(_) => {
                            refused = None;
                            break;
                        }
                        Err(e) => {
                            tx.batch_execute("ROLLBACK TO SAVEPOINT partitioning")
                                .await
                                .map_err(pg)?;
                            refused = Some(format!("{relation}: {}", pg_error_message(&e)));
                        }
                    }
                }
                if let Some(refused) = refused {
                    return Err(refused);
                }
            }
            let schema_only = self
                .schema_only_tables
                .contains(&(hypertable.schema.clone(), hypertable.name.clone()));
            if let Some(source) = rows.filter(|_| !schema_only) {
                copy_rows(source, &tx, hypertable)
                    .await
                    .map_err(|e| format!("copying the rows of {relation}: {e}"))?;
            }
        }
        tx.commit().await.map_err(pg)
    }
}

/// What both sides of [`copy_rows`] set, so each value's text reads the same on the target as it
/// was written on the source. Not binary: that carries OIDs, which differ between databases, for
/// `regclass` values and the element types of arrays and composites of user-defined types. With
/// only `pg_catalog` on the search path, `regclass` and its kin are written schema-qualified.
const PORTABLE_TEXT_SETTINGS: &str = "SET LOCAL DateStyle = 'ISO, YMD';
     SET LOCAL IntervalStyle = 'postgres';
     SET LOCAL TimeZone = 'UTC';
     SET LOCAL extra_float_digits = 3;
     SET LOCAL bytea_output = 'hex';
     SET LOCAL lc_monetary = 'C';
     SET LOCAL search_path = pg_catalog";

/// Stream the rows of `hypertable` from `source`, a session inside the dump's snapshot, into
/// `target`. A `COPY` of a hypertable itself reads none of its rows, which live in its chunks: the
/// source side copies a query instead.
async fn copy_rows(
    source: &tokio_postgres::Client,
    target: &tokio_postgres::Transaction<'_>,
    hypertable: &Hypertable,
) -> std::result::Result<(), String> {
    let pg = |e: tokio_postgres::Error| pg_error_message(&e);
    let relation = hypertable.relation();
    let columns = hypertable
        .columns
        .iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    source
        .batch_execute(PORTABLE_TEXT_SETTINGS)
        .await
        .map_err(pg)?;
    target
        .batch_execute(PORTABLE_TEXT_SETTINGS)
        .await
        .map_err(pg)?;
    let rows = source
        .copy_out(&format!(
            "COPY (SELECT {columns} FROM {relation}) TO STDOUT"
        ))
        .await
        .map_err(pg)?;
    let sink = target
        .copy_in(&format!("COPY {relation} ({columns}) FROM STDIN"))
        .await
        .map_err(pg)?;
    futures::pin_mut!(rows, sink);
    while let Some(chunk) = rows.next().await {
        sink.send(chunk.map_err(pg)?).await.map_err(pg)?;
    }
    sink.finish().await.map_err(pg)?;
    Ok(())
}

/// `lines` in a file of their own, or none when there are no lines.
fn write_lines(lines: &[String]) -> Result<Option<DumpFile>> {
    if lines.is_empty() {
        return Ok(None);
    }
    let file = DumpFile::new()?;
    std::fs::File::create(&file.path)
        .and_then(|mut f| f.write_all(lines.join("\n").as_bytes()))
        .map_err(|e| Error::internal_err(format!("Failed to write a dump's file: {e}")))?;
    Ok(Some(file))
}

/// `listing`, as `pg_restore --list` prints it, with the entries for `skipped` objects and the
/// comments on `uncommented_schemas` commented out. An entry reads `<id>; <catalog oid>
/// <object oid> <type> <schema> <name> <owner>`. A comment's entry carries no oids, and names the
/// schema it is on as pg_dump writes it, quoted only when it has to be.
fn skip_entries(
    listing: &str,
    skipped: &BTreeSet<(u32, u32)>,
    uncommented_schemas: &[String],
) -> String {
    let skip = |line: &str| -> bool {
        let Some((_, entry)) = line.split_once("; ") else {
            return false;
        };
        let mut oids = entry.split_whitespace();
        let object = (
            oids.next().and_then(|o| o.parse().ok()),
            oids.next().and_then(|o| o.parse().ok()),
        );
        if let (Some(catalog), Some(oid)) = object {
            if skipped.contains(&(catalog, oid)) {
                return true;
            }
        }
        let Some(commented) = entry.strip_prefix("0 0 COMMENT - SCHEMA ") else {
            return false;
        };
        uncommented_schemas.iter().any(|schema| {
            [schema.clone(), quote_ident(schema)]
                .iter()
                .any(|name| commented == name || commented.starts_with(&format!("{name} ")))
        })
    };
    listing
        .lines()
        .map(|line| {
            if skip(line) {
                format!(";{line}")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A `schema.name` as pg_dump writes it, each part double-quoted only when it has to be, unquoted.
fn parse_qualified(qualified: &str) -> Option<(String, String)> {
    let (schema, rest) = parse_ident(qualified)?;
    let (name, rest) = parse_ident(rest.strip_prefix('.')?)?;
    rest.is_empty().then_some((schema, name))
}

fn parse_ident(s: &str) -> Option<(String, &str)> {
    let Some(quoted) = s.strip_prefix('"') else {
        let end = s
            .find(|c: char| c == '.' || c.is_whitespace())
            .unwrap_or(s.len());
        return (end > 0).then(|| (s[..end].to_string(), &s[end..]));
    };
    let mut ident = String::new();
    let mut rest = quoted;
    loop {
        let close = rest.find('"')?;
        ident.push_str(&rest[..close]);
        rest = &rest[close + 1..];
        match rest.strip_prefix('"') {
            Some(after) => {
                ident.push('"');
                rest = after;
            }
            None => return Some((ident, rest)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_qualified, skip_entries};

    #[test]
    fn parse_qualified_unquotes_what_pg_dump_quotes() {
        let parsed = |s: &str| parse_qualified(s).map(|(a, b)| format!("{a}|{b}"));
        assert_eq!(parsed("public.metrics").as_deref(), Some("public|metrics"));
        assert_eq!(
            parsed("\"My.Schema\".\"a\"\"b\"").as_deref(),
            Some("My.Schema|a\"b")
        );
        assert_eq!(parsed("public.metrics ADD"), None);
        assert_eq!(parsed("metrics"), None);
    }

    #[test]
    fn skip_entries_comments_out_only_the_skipped_objects() {
        let listing = ";\n; Archive created at 2026-11-28\n\
                       278; 1259 17838 TABLE public m postgres\n\
                       3711; 2620 17842 TRIGGER public m ts_insert_blocker postgres\n\
                       3712; 2620 17843 TRIGGER public m audit postgres\n\
                       6459; 0 0 COMMENT - SCHEMA \"My Ext\" postgres\n\
                       6461; 0 0 COMMENT - SCHEMA extensions postgres\n\
                       6462; 0 0 COMMENT - SCHEMA extensions_old postgres\n\
                       6463; 0 0 COMMENT - EXTENSION extensions ";
        let kept = skip_entries(
            listing,
            &[(2620, 17842)].into_iter().collect(),
            &["My Ext".to_string(), "extensions".to_string()],
        );
        assert_eq!(
            kept.lines().collect::<Vec<_>>(),
            [
                ";",
                "; Archive created at 2026-11-28",
                "278; 1259 17838 TABLE public m postgres",
                ";3711; 2620 17842 TRIGGER public m ts_insert_blocker postgres",
                "3712; 2620 17843 TRIGGER public m audit postgres",
                ";6459; 0 0 COMMENT - SCHEMA \"My Ext\" postgres",
                ";6461; 0 0 COMMENT - SCHEMA extensions postgres",
                "6462; 0 0 COMMENT - SCHEMA extensions_old postgres",
                "6463; 0 0 COMMENT - EXTENSION extensions ",
            ]
        );
    }
}
