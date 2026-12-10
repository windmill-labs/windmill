use anyhow::anyhow;
use chrono::Utc;
use std::{collections::HashMap, str::FromStr, sync::Arc, vec};
use windmill_parser::Arg;

use futures::{future::BoxFuture, FutureExt, StreamExt};
use itertools::Itertools;
use oracle::sql_type::{InnerValue, OracleType, ToSql};
use serde::{Deserialize, Serialize};
use serde_json::{json, value::RawValue, Value};
use uuid::Uuid;
use windmill_common::{
    error::{to_anyhow, Error},
    worker::{to_raw_value, Connection, SqlResultCollectionStrategy},
};
use windmill_queue::MiniPulledJob;

use windmill_parser_sql::{
    parse_db_resource, parse_oracledb_sig, parse_s3_mode, parse_sql_blocks,
    parse_sql_statement_named_params,
};
use windmill_queue::CanceledBy;

use crate::{
    common::{
        build_args_values, check_executor_binary_exists, get_reserved_variables,
        s3_mode_args_to_worker_data, s3_stream_and_upload_with_logs, OccupancyMetrics,
        S3ModeWorkerData,
    },
    handle_child::run_future_with_polling_update_job_poller,
    sanitized_sql_params::sanitize_and_interpolate_unsafe_sql_args,
};
use windmill_common::client::AuthedClient;
use windmill_common::worker::CLOUD_HOSTED;

#[derive(Deserialize)]
struct OracleDatabase {
    user: String,
    password: String,
    database: String,
}

/// Parses the resource's `database` field as `[tcp://|tcps://]host[:port]/service_name` and
/// returns the connect string rebuilt from those parts. The client library would also accept
/// connect descriptors, TNS aliases and `?` parameters, which resolve against the worker's own
/// files and local sockets: on a cloud-hosted instance, whose workers are shared between
/// workspaces, only a plain network address is passed to it.
fn connect_target(target: &str) -> windmill_common::error::Result<String> {
    let invalid = || {
        Error::BadRequest(format!(
            "Invalid Oracle connection string `{target}`: expected host[:port]/service_name, \
             optionally prefixed with tcp:// or tcps://"
        ))
    };
    let target = target.trim();
    let (scheme, rest) = if let Some(rest) = target.strip_prefix("tcps://") {
        ("tcps://", rest)
    } else if let Some(rest) = target.strip_prefix("tcp://") {
        ("", rest)
    } else {
        ("", target.strip_prefix("//").unwrap_or(target))
    };
    let (address, service) = rest.split_once('/').ok_or_else(invalid)?;
    if service.is_empty()
        || !service
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '$' | '#' | '-'))
    {
        return Err(invalid());
    }
    let (host, port) = if let Some(v6) = address.strip_prefix('[') {
        let (ip, after) = v6.split_once(']').ok_or_else(invalid)?;
        ip.parse::<std::net::Ipv6Addr>().map_err(|_| invalid())?;
        let port = match after {
            "" => None,
            p => Some(p.strip_prefix(':').ok_or_else(invalid)?),
        };
        (format!("[{ip}]"), port)
    } else {
        let (host, port) = match address.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (address, None),
        };
        if host.is_empty()
            || host.starts_with(['-', '.'])
            || !host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            return Err(invalid());
        }
        (host.to_string(), port)
    };
    let port = match port {
        Some(p) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => {
            match p.parse::<u16>() {
                Ok(p) if p != 0 => format!(":{p}"),
                _ => return Err(invalid()),
            }
        }
        Some(_) => return Err(invalid()),
        None => String::new(),
    };
    Ok(format!("{scheme}{host}{port}/{service}"))
}

/// Parameters of the `BEQ` protocol, which starts a local program instead of connecting.
const LOCAL_PROGRAM_PARAMETERS: &[&str] = &["PROGRAM", "ARGV0", "ARGS", "ENVS"];
/// Protocols that start a local program (`BEQ`) or reach a local socket (`IPC`).
const LOCAL_PROTOCOLS: &[&str] = &["BEQ", "IPC"];

/// `target` upper-cased without quotes, escapes or whitespace, so a keyword is found whether or
/// not it is quoted (Oracle Net accepts both quote characters).
fn without_quoting(target: &str) -> String {
    target
        .chars()
        .filter(|c| !matches!(c, '"' | '\'' | '\\') && !c.is_whitespace())
        .collect::<String>()
        .to_uppercase()
}

/// The `KEY=value` pairs of a connect descriptor or of an Easy Connect string's `?` parameters,
/// at any nesting depth, from [`without_quoting`]: a quoted value containing a delimiter is split
/// too, which only adds pairs.
fn connect_string_parameters(target: &str) -> Vec<(String, String)> {
    without_quoting(target)
        .split(['(', ')', '?', '&'])
        .filter_map(|part| part.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// The connect strings a self-hosted instance passes to the client: TNS descriptors, aliases and
/// Easy Connect strings, wallets and client configuration included, but nothing that starts a
/// local program or reaches a local socket.
fn check_connect_string(target: &str) -> windmill_common::error::Result<()> {
    let refuse = |what: String| {
        Err(Error::BadRequest(format!(
            "Invalid Oracle connection string: {what}. Connections that start a local program \
             (BEQ) or use a local socket (IPC) are not supported"
        )))
    };
    let trimmed = target.trim();
    if let Some((scheme, _)) = trimmed.split_once("://") {
        let scheme = without_quoting(scheme);
        if LOCAL_PROTOCOLS.contains(&scheme.as_str()) {
            return refuse(format!(
                "the `{}://` prefix is not supported",
                scheme.to_lowercase()
            ));
        }
    }
    for (key, value) in connect_string_parameters(trimmed) {
        if key == "PROTOCOL" && LOCAL_PROTOCOLS.contains(&value.as_str()) {
            return refuse(format!("the {value} protocol is not supported"));
        }
        if LOCAL_PROGRAM_PARAMETERS.contains(&key.as_str()) {
            return refuse(format!("the {key} parameter is not supported"));
        }
    }
    Ok(())
}

lazy_static::lazy_static! {
    static ref ORACLE_LIB_DIR: String = std::env::var("ORACLE_LIB_DIR").unwrap_or_else(|_| "/opt/oracle/23/lib".to_string());
}

pub fn do_oracledb_inner<'a>(
    query: &str,
    params: Vec<(String, Box<dyn ToSql + Send + Sync>)>,
    conn: Arc<std::sync::Mutex<oracle::Connection>>,
    column_order: Option<&'a mut Option<Vec<String>>>,
    skip_collect: bool,
    first_row_only: bool,
    s3: Option<S3ModeWorkerData>,
    job_id: Uuid,
    workspace_id: &'a str,
    log_conn: &'a Connection,
) -> windmill_common::error::Result<BoxFuture<'a, windmill_common::error::Result<Vec<Box<RawValue>>>>>
{
    let qw = query.trim_end_matches(';').to_string();

    let result_f = async move {
        let param_names = parse_sql_statement_named_params(&qw, ':')
            .into_iter()
            .map(|x| x.into_bytes())
            .collect_vec();

        if skip_collect {
            tokio::task::spawn_blocking(move || {
                let c = conn.lock()?;

                let params2: Vec<(&str, &dyn ToSql)> = params
                    .iter()
                    .filter(|(k, _)| param_names.contains(&k.clone().into_bytes()))
                    .map(|(key, val)| (key.as_str(), &**val as &dyn ToSql))
                    .collect();

                let mut stmt = c.statement(&qw).build()?;

                match stmt.statement_type() {
                    oracle::StatementType::Select => {
                        stmt.query_named(&params2)?;
                    }
                    _ => {
                        stmt.execute_named(&params2)?;
                        c.commit()?;
                    }
                }
                oracle::Result::Ok(())
            })
            .await
            .map_err(to_anyhow)?
            .map_err(to_anyhow)?;

            Ok(vec![])
        } else {
            // We use an mpsc because we need an async stream for s3 mode. However since everything is sync
            // in rust-oracle, I assumed that calling ResultSet::next() is blocking when it has to refetch.
            let (tx, rx) = tokio::sync::mpsc::channel::<oracle::Result<Value>>(1000);
            let (column_order_oneshot_tx, column_order_oneshot_rx) =
                tokio::sync::oneshot::channel::<Option<Vec<String>>>();
            let mut column_order_oneshot_tx = Some(column_order_oneshot_tx);
            let rows_stream = tokio_stream::wrappers::ReceiverStream::new(rx);
            tokio::task::spawn_blocking(move || {
                let result = (|| {
                    let tx = tx.clone();
                    let params2: Vec<(&str, &dyn ToSql)> = params
                        .iter()
                        .filter(|(k, _)| param_names.contains(&k.clone().into_bytes()))
                        .map(|(key, val)| (key.as_str(), &**val as &dyn ToSql))
                        .collect();

                    let c = conn.lock()?;
                    let mut stmt = c.statement(&qw).build()?;

                    match stmt.statement_type() {
                        oracle::StatementType::Select => {
                            let mut result_rows = stmt.query_named(&params2)?.enumerate();
                            while let Some((i, row)) = result_rows.next() {
                                match row {
                                    Ok(row) => {
                                        // If first row, infer column order and send it to the channel
                                        if i == 0 {
                                            let col_order: Vec<String> = row
                                                .column_info()
                                                .iter()
                                                .map(|x| x.name().to_string())
                                                .collect::<Vec<String>>();
                                            let _ = column_order_oneshot_tx
                                                .take()
                                                .unwrap()
                                                .send(Some(col_order));
                                        }

                                        // called in a spawn_blocking synchronous context, unwrap won't panic
                                        tx.blocking_send(Ok(convert_row_to_value(row))).unwrap()
                                    }
                                    Err(e) => {
                                        tx.blocking_send(Err(e)).unwrap();
                                        break;
                                    }
                                }
                                if first_row_only {
                                    break;
                                }
                            }
                        }
                        _ => {
                            stmt.execute_named(&params2)?;
                            c.commit()?;
                        }
                    };
                    drop(column_order_oneshot_tx);
                    Ok::<_, oracle::Error>(())
                })();
                match result {
                    Ok(_) => {}
                    Err(e) => tx.blocking_send(Err(e)).unwrap(),
                }
                // all instances of tx should be dropped here
            });

            if let Ok(Some(col_order)) = column_order_oneshot_rx.await {
                if let Some(column_order) = column_order {
                    *column_order = Some(col_order);
                }
            }

            if let Some(s3) = s3 {
                s3_stream_and_upload_with_logs(
                    "OracleDB",
                    rows_stream.boxed(),
                    &s3,
                    job_id,
                    workspace_id,
                    log_conn,
                )
                .await?;
                return Ok(vec![to_raw_value(&s3.to_return_s3_obj())]);
            } else {
                let rows: Vec<_> = rows_stream.collect().await;
                Ok(rows
                    .into_iter()
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(to_anyhow)?
                    .iter()
                    .map(to_raw_value)
                    .collect::<Vec<_>>())
            }
        }
    };

    Ok(result_f.boxed())
}

fn convert_row_to_value(row: oracle::Row) -> serde_json::Value {
    let mut map = serde_json::Map::new();

    for (key, value) in row.column_info().iter().zip(row.sql_values()) {
        map.insert(
            key.name().to_string(),
            convert_oracledb_value_to_json(value, key.oracle_type()),
        );
    }
    serde_json::Value::Object(map)
}

fn conversion_error<T: Serialize>(r: Result<T, oracle::Error>) -> serde_json::Value {
    match r {
        Ok(v) => json!(v),
        Err(e) => json!(format!("Error converting value: {:?}", e)),
    }
}

fn convert_oracledb_value_to_json(v: &oracle::SqlValue, c: &OracleType) -> serde_json::Value {
    match v.as_inner_value() {
        Err(_) => serde_json::Value::Null,
        Ok(iv) => match iv {
            InnerValue::Int64(n) => json!(n),
            InnerValue::UInt64(n) => json!(n),
            InnerValue::Float(n) => json!(n),
            InnerValue::Double(n) => json!(n),
            InnerValue::Char(n) => json!(String::from_utf8_lossy(n)),
            InnerValue::Number(n) => json!(n),
            InnerValue::Boolean(n) => json!(n),
            InnerValue::Timestamp(_) => conversion_error(v.get::<String>()),
            InnerValue::IntervalDS(_) => conversion_error(v.get::<String>()),
            InnerValue::IntervalYM(_) => conversion_error(v.get::<String>()),
            InnerValue::Clob(_) => json!("Unsupported type Clob"),
            InnerValue::Blob(_) => json!("Unsupported type Blob"),
            InnerValue::Rowid(_) => json!("Unsupported type Rowid"),
            InnerValue::Object(_) => json!("Unsuppported type Object"),
            InnerValue::Stmt(_) => json!("Unsupported type Stmt"),
            InnerValue::Raw(b) => {
                match c {
                    OracleType::Varchar2(_)
                    | OracleType::NVarchar2(_)
                    | OracleType::Char(_)
                    | OracleType::NChar(_)
                    | OracleType::Json
                    | OracleType::Xml => {
                        let s = String::from_utf8_lossy(b);
                        json!(s)
                    }

                    // OracleType::Rowid => todo!(),
                    // OracleType::Raw(_) => todo!(),
                    //
                    // OracleType::BinaryFloat => todo!(),
                    // OracleType::BinaryDouble => todo!(),
                    // OracleType::Number(_, _) => todo!(),
                    // OracleType::Float(_) => todo!(),
                    // OracleType::Int64 => todo!(),
                    // OracleType::UInt64 => todo!(),
                    // OracleType::Long => todo!(),
                    // OracleType::LongRaw => todo!(),
                    OracleType::Date
                    | OracleType::Timestamp(_)
                    | OracleType::TimestampTZ(_)
                    | OracleType::TimestampLTZ(_)
                    | OracleType::IntervalDS(_, _)
                    | OracleType::IntervalYM(_) => conversion_error(v.get::<String>()),

                    // OracleType::CLOB => todo!(),
                    // OracleType::NCLOB => todo!(),
                    // OracleType::BLOB => todo!(),
                    // OracleType::BFILE => todo!(),
                    // OracleType::RefCursor => todo!(),
                    // OracleType::Boolean => todo!(),
                    // OracleType::Object(_) => todo!(),
                    _ => json!(format!("Unsupported type: {c:?}")),
                }
            }
            _ => json!(format!("Unsupported type: {c:?}")),
        },
    }
}

fn get_statement_values(
    sig: Vec<Arg>,
    job_args: &HashMap<String, Value>,
    args_to_skip: &Vec<String>,
) -> (Vec<(String, Box<dyn ToSql + Send + Sync>)>, Vec<String>) {
    let mut statement_values = vec![];
    let mut errors = vec![];

    for arg in &sig {
        if args_to_skip.contains(&arg.name) {
            continue;
        }
        let arg_t = arg.otyp.clone().unwrap_or_else(|| "text".to_string());
        let arg_n = arg.name.clone();
        let oracle_v: Box<dyn ToSql + Send + Sync> = match job_args
            .get(arg.name.as_str())
            .unwrap_or_else(|| &json!(null))
        {
            // Value::Null => todo!(),
            Value::Bool(b) => Box::new(*b),
            Value::String(s)
                if arg_t == "timestamp"
                    || arg_t == "datetime"
                    || arg_t == "date"
                    || arg_t == "time" =>
            {
                if let Ok(d) = chrono::DateTime::<Utc>::from_str(s.as_str()) {
                    Box::new(d)
                } else {
                    Box::new(s.clone())
                }
            }
            Value::String(s) => Box::new(s.clone()),
            Value::Number(n)
                if n.is_i64()
                    && (arg_t == "int"
                        || arg_t == "integer"
                        || arg_t == "smallint"
                        || arg_t == "bigint") =>
            {
                Box::new(n.as_i64().unwrap())
            }
            Value::Number(n) if n.is_f64() && arg_t == "float" => {
                Box::new(n.as_f64().unwrap() as f32)
            }
            Value::Number(n) if n.is_i64() && arg_t == "float" => {
                Box::new(n.as_i64().unwrap() as f32)
            }
            Value::Number(n) if n.is_u64() && arg_t == "uint" => Box::new(n.as_u64().unwrap()),
            Value::Number(n)
                if n.is_f64() && (arg_t == "real" || arg_t == "dec" || arg_t == "fixed") =>
            {
                Box::new(n.as_f64().unwrap())
            }
            Value::Number(n)
                if n.is_i64() && (arg_t == "real" || arg_t == "dec" || arg_t == "fixed") =>
            {
                Box::new(n.as_i64().unwrap() as f64)
            }
            value @ _ => {
                errors.push(format!(
                    "Unsupported type in query: {value:?} and signature {arg_t:?} for {arg_n}"
                ));
                continue;
            }
        };

        statement_values.push((arg_n, oracle_v));
    }

    (statement_values, errors)
}

pub async fn do_oracledb(
    job: &MiniPulledJob,
    client: &AuthedClient,
    query: &str,
    conn: &Connection,
    mem_peak: &mut i32,
    canceled_by: &mut Option<CanceledBy>,
    worker_name: &str,
    column_order: &mut Option<Vec<String>>,
    occupancy_metrics: &mut OccupancyMetrics,
    parent_runnable_path: Option<String>,
) -> windmill_common::error::Result<Box<RawValue>> {
    check_executor_binary_exists(
        "the Oracle client lib",
        ORACLE_LIB_DIR.as_str(),
        "Oracle Database",
    )?;

    let job_args = build_args_values(job, client, conn).await?;

    let inline_db_res_path = parse_db_resource(&query);
    let s3 = parse_s3_mode(&query)?.map(|s3| s3_mode_args_to_worker_data(s3, client.clone(), job));

    let db_arg = if let Some(inline_db_res_path) = inline_db_res_path {
        Some(
            client
                .get_resource_value_interpolated::<serde_json::Value>(
                    &inline_db_res_path,
                    Some(job.id.to_string()),
                )
                .await?,
        )
    } else {
        job_args.get("database").cloned()
    };

    let database = if let Some(db) = db_arg {
        serde_json::from_value::<OracleDatabase>(db)
            .map_err(|e| Error::ExecutionErr(e.to_string()))?
    } else {
        return Err(Error::BadRequest("Missing database argument".to_string()));
    };

    let annotations = windmill_common::worker::SqlAnnotations::parse(query);
    let collection_strategy = if annotations.return_last_result {
        SqlResultCollectionStrategy::LastStatementAllRows
    } else {
        annotations.result_collection
    };

    let sig = parse_oracledb_sig(query)
        .map_err(|x| Error::ExecutionErr(x.to_string()))?
        .args;

    let reserved_variables =
        get_reserved_variables(job, &client.token, conn, parent_runnable_path).await?;

    let (query, args_to_skip) =
        sanitize_and_interpolate_unsafe_sql_args(query, &sig, &job_args, &reserved_variables)?;

    let (_, errors) = get_statement_values(sig.clone(), &job_args, &args_to_skip);

    if !errors.is_empty() {
        return Err(Error::ExecutionErr(errors.join("\n")));
    }

    if !oracle::InitParams::is_initialized() {
        let _ = oracle::InitParams::new()
            .oracle_client_lib_dir(ORACLE_LIB_DIR.as_str())
            .map_err(|e| anyhow!("Failed to initialize oracle client: {e}"))?
            .init();
    }

    let connect_string = if *CLOUD_HOSTED {
        connect_target(&database.database)?
    } else {
        check_connect_string(&database.database)?;
        database.database.clone()
    };
    let oracle_conn = tokio::task::spawn_blocking(move || {
        oracle::Connection::connect(database.user, database.password, connect_string)
            .map_err(|e| Error::ExecutionErr(e.to_string()))
    })
    .await
    .map_err(to_anyhow)??;

    let conn_a = Arc::new(std::sync::Mutex::new(oracle_conn));

    let queries = parse_sql_blocks(&query, false);

    let result_f = async move {
        let mut results = vec![];
        for (i, q) in queries.iter().enumerate() {
            let (vals, _) = get_statement_values(sig.clone(), &job_args, &args_to_skip);

            let result = do_oracledb_inner(
                q,
                vals,
                conn_a.clone(),
                if i == queries.len() - 1
                    && s3.is_none()
                    && collection_strategy.collect_last_statement_only(queries.len())
                    && !collection_strategy.collect_scalar()
                {
                    Some(column_order)
                } else {
                    None
                },
                collection_strategy.collect_last_statement_only(queries.len())
                    && i < queries.len() - 1,
                collection_strategy.collect_first_row_only(),
                s3.clone(),
                job.id,
                &job.workspace_id,
                conn,
            )?
            .await?;
            results.push(result);
        }

        collection_strategy.collect(results)
    };

    let result = run_future_with_polling_update_job_poller(
        job.id,
        job.timeout,
        conn,
        mem_peak,
        canceled_by,
        result_f,
        worker_name,
        &job.workspace_id,
        &mut Some(occupancy_metrics),
        Box::pin(futures::stream::once(async { 0 })),
    )
    .await?;

    let raw_result = windmill_common::worker::to_raw_value(&json!(result));
    *mem_peak = (raw_result.get().len() / 1000) as i32;

    return Ok(raw_result);
}

#[cfg(test)]
mod tests {
    use super::connect_target;

    #[test]
    fn plain_address_is_accepted_and_rebuilt() {
        for (input, expected) in [
            (
                "db.example.com:1521/ORCLPDB1",
                "db.example.com:1521/ORCLPDB1",
            ),
            ("  10.0.0.5:1521/FREEPDB1 ", "10.0.0.5:1521/FREEPDB1"),
            ("db_host/svc.example$1#a-b", "db_host/svc.example$1#a-b"),
            ("//db:1521/svc", "db:1521/svc"),
            ("tcp://db:1521/svc", "db:1521/svc"),
            ("tcps://db:2484/svc", "tcps://db:2484/svc"),
            ("[::1]:1521/svc", "[::1]:1521/svc"),
            ("db:01521/svc", "db:1521/svc"),
        ] {
            assert_eq!(connect_target(input).unwrap(), expected, "{input}");
        }
    }

    #[test]
    fn target_other_than_host_port_service_is_rejected() {
        for input in [
            "",
            "db:1521",
            "db:1521/",
            "MYALIAS",
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=db)(PORT=1521))(CONNECT_DATA=(SERVICE_NAME=svc)))",
            "db:1521/svc?wallet_location=/tmp/w",
            "db:1521/svc?ssl_server_dn_match=true",
            "user@db:1521/svc",
            "db :1521/svc",
            "db:1521/svc name",
            "db:15x1/svc",
            "db:+1521/svc",
            "db:99999/svc",
            "db:0/svc",
            "db:/svc",
            "-db:1521/svc",
            "db:1521/svc:dedicated",
            "db:1521/svc/inst",
            "ipc://key/svc",
            "config-file:///tmp/cfg.json",
            "[not-ipv6]:1521/svc",
            "[::1]x/svc",
        ] {
            assert!(connect_target(input).is_err(), "{input} should be rejected");
        }
    }

    #[test]
    fn network_connect_strings_are_accepted() {
        for input in [
            "db.example.com:1521/ORCLPDB1",
            "tcps://db:2484/svc?ssl_server_dn_match=on&ssl_server_cert_dn=\"CN=db,O=Acme\"",
            "db1,db2:1521/svc?connect_timeout=5",
            "PRODDB",
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=db)(PORT=1521))(CONNECT_DATA=(SERVICE_NAME=svc)))",
            "(DESCRIPTION_LIST=(DESCRIPTION=(ADDRESS_LIST=(LOAD_BALANCE=on)\
             (ADDRESS=(PROTOCOL=tcps)(HOST=a)(PORT=2484))(ADDRESS=(PROTOCOL=TCP)(HOST=b)(PORT=1521)))\
             (CONNECT_DATA=(SERVICE_NAME=svc))(SECURITY=(SSL_SERVER_CERT_DN=\"CN=a\"))))",
            // Wallets, client configuration and token files, as mTLS setups use them.
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCPS)(HOST=db)(PORT=1522))(CONNECT_DATA=(SERVICE_NAME=svc))\
             (SECURITY=(MY_WALLET_DIRECTORY=/opt/wallet)))",
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCPS)(HOST=db)(PORT=2484))(CONNECT_DATA=(SID=x))\
             (SECURITY=(wallet_location=(SOURCE=(METHOD=FILE)(METHOD_DATA=(DIRECTORY=/opt/w))))))",
            "tcps://adb.eu-frankfurt-1.oraclecloud.com:1522/svc_high?wallet_location=/opt/wallet",
            "db:1521/svc?ssl_server_dn_match=on&tns_admin=/opt/tns",
            "db:1521/svc?token_auth=oci_token",
            "ldaps://ldap.example.com:636/sales,cn=OracleContext,dc=example,dc=com",
            "config-file:///opt/oracle/cfg.json",
            "config-ociobject://objectstorage.example.com/n/ns/b/cfg/o/payload.json",
            // A value naming a keyword is not a parameter named by it.
            "db:1521/svc?application_name=PROGRAM",
        ] {
            assert!(super::check_connect_string(input).is_ok(), "{input}");
        }
    }

    #[test]
    fn connect_strings_starting_local_programs_or_using_local_ipc_are_rejected() {
        for input in [
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=BEQ)(PROGRAM=/bin/true))(CONNECT_DATA=(SID=x)))",
            "( description = ( address = ( protocol = beq ) ) ( connect_data = ( sid = x ) ) )",
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=\"ipc\")(KEY=k))(CONNECT_DATA=(SID=x)))",
            "(DESCRIPTION=(ADDRESS=(PROTOCOL='ipc')(KEY=k))(CONNECT_DATA=(SID=x)))",
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=i\\pc)(KEY=k))(CONNECT_DATA=(SID=x)))",
            "(DESCRIPTION_LIST=(DESCRIPTION=(ADDRESS_LIST=(ADDRESS=(PROTOCOL=TCP)(HOST=a)(PORT=1))\
             (ADDRESS=(PROTOCOL=IpC)(KEY=k)))(CONNECT_DATA=(SID=x))))",
            // Quoting does not hide a parameter name, with either quote character.
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST='db)(PROGRAM=/bin/sh')(PORT=1))(CONNECT_DATA=(SID=x)))",
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=\"db)(ARGV0=x\")(PORT=1))(CONNECT_DATA=(SID=x)))",
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=db)('ARGS'=x)(PORT=1)))",
            "(DESCRIPTION=(ADDRESS=(\"ENVS\"=X=1)(PROTOCOL=TCP)(HOST=db)(PORT=1)))",
            "db:1521/svc?program=/bin/sh",
            "db:1521/svc?x=1&'Args'=y",
            "ipc://key/svc",
            "beq://x",
            "BEQ://x",
            "\"beq\"://x",
            "b\\eq://x",
        ] {
            assert!(
                super::check_connect_string(input).is_err(),
                "{input} should be rejected"
            );
        }
    }
}
