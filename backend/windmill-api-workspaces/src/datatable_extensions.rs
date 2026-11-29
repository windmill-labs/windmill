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

use std::collections::BTreeSet;
use std::io::Write;

use windmill_common::error::{pg_error_message, Error, Result};
use windmill_common::{DatabaseExtension, PgDatabase, DB};

use crate::workspaces::{
    pg_dump_database, pg_import_dump, pg_restore_list, pg_restore_script, DumpFile, PgDumpOptions,
};

const TIMESCALEDB: &str = "timescaledb";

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

/// Read what copying `source` takes: its extensions. Refuses, before anything is created, what a
/// copy cannot carry.
pub(crate) async fn read_extension_plan(
    db: &DB,
    source: &PgDatabase,
    schema_only: bool,
) -> Result<ExtensionPlan> {
    let (client, connection) = source.connect(Some(db)).await?;
    let join_handle = tokio::spawn(async move { connection.await });
    let plan = read_plan(&client, &source.dbname, schema_only).await;
    drop(client);
    windmill_common::shutdown_pg_connection(join_handle).await?;
    plan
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

    if plan.extensions.iter().any(|e| e.name == TIMESCALEDB) {
        refuse_hypertables(client, dbname).await?;
    }
    if !schema_only {
        refuse_extension_rows(client, dbname).await?;
    }
    Ok(plan)
}

/// Refuse a copy with data of a database whose extensions' configuration tables hold rows of its
/// users, such as PostGIS's custom spatial references: leaving the extensions out of the dump
/// leaves those rows out too, and the copy's role could not write them anyway. TimescaleDB's always
/// hold bookkeeping its copy in the new database writes again, and its hypertables are refused on
/// their own.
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

/// Refuse a database with TimescaleDB hypertables: their rows live in chunk tables and catalog
/// rows of TimescaleDB's, which a replay as the copy's role can neither write nor reproduce.
async fn refuse_hypertables(client: &tokio_postgres::Client, dbname: &str) -> Result<()> {
    let hypertables: Vec<String> = client
        .query(
            "SELECT format('%I.%I', hypertable_schema, hypertable_name)
             FROM timescaledb_information.hypertables ORDER BY 1",
            &[],
        )
        .await
        .map_err(source_err(dbname))?
        .iter()
        .map(|row| row.get(0))
        .collect();
    if !hypertables.is_empty() {
        return Err(Error::BadRequest(format!(
            "Database '{dbname}' has TimescaleDB hypertables ({}), which a copy cannot carry yet",
            hypertables.join(", ")
        )));
    }
    Ok(())
}

impl ExtensionPlan {
    /// The extensions a database made to be this copy is created with, on a cluster Windmill
    /// manages, by its administrator.
    pub(crate) fn database_extensions(&self) -> Vec<DatabaseExtension> {
        self.extensions.clone()
    }

    /// Dump `source`, the database this plan was read from, as the script [`Self::restore`]
    /// replays. Extensions are left out, their dependents with them, which leaving their archive
    /// entries out of the replay would not do. `no_acl` as in [`PgDumpOptions`]; ownership never
    /// carries over, as the restore runs as the target's connection user.
    pub(crate) async fn dump(
        &self,
        db: &DB,
        source: &PgDatabase,
        schema_only: bool,
        no_acl: bool,
    ) -> Result<DumpFile> {
        let filter = write_lines(
            &self
                .extensions
                .iter()
                .map(|e| format!("exclude extension {}", quote_ident(&e.name)))
                .collect::<Vec<_>>(),
        )?;
        let archive = pg_dump_database(
            source,
            PgDumpOptions {
                schema_only,
                archive: true,
                filter: filter.as_ref().map(|f| f.path.as_path()),
                ..Default::default()
            },
        )
        .await?;
        // A hypertable made since the plan was read would be dumped as a plain table without its
        // chunks. One made after the dump's snapshot is not in the dump at all.
        if self.extensions.iter().any(|e| e.name == TIMESCALEDB) {
            let (client, connection) = source.connect(Some(db)).await?;
            let join_handle = tokio::spawn(async move { connection.await });
            let refused = refuse_hypertables(&client, &source.dbname).await;
            drop(client);
            windmill_common::shutdown_pg_connection(join_handle).await?;
            refused?;
        }
        let list = self.restore_list(&archive).await?;
        pg_restore_script(
            &archive,
            list.as_ref().map(|l| l.path.as_path()),
            true,
            no_acl,
        )
        .await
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
    /// one, then the dump.
    ///
    /// Authorization: none. Callers MUST have authorized writing to `target`.
    pub(crate) async fn restore(
        &self,
        db: &DB,
        dump: &DumpFile,
        target: &PgDatabase,
    ) -> Result<()> {
        self.prepare_target(db, target).await?;
        pg_import_dump(target, dump).await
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

#[cfg(test)]
mod tests {
    use super::skip_entries;

    #[test]
    fn skip_entries_comments_out_only_the_skipped_objects() {
        let listing = ";\n; Archive created at 2026-11-28\n\
                       278; 1259 17838 TABLE public m postgres\n\
                       3711; 2620 17842 TRIGGER public m retired postgres\n\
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
                ";3711; 2620 17842 TRIGGER public m retired postgres",
                "3712; 2620 17843 TRIGGER public m audit postgres",
                ";6459; 0 0 COMMENT - SCHEMA \"My Ext\" postgres",
                ";6461; 0 0 COMMENT - SCHEMA extensions postgres",
                "6462; 0 0 COMMENT - SCHEMA extensions_old postgres",
                "6463; 0 0 COMMENT - EXTENSION extensions ",
            ]
        );
    }
}
