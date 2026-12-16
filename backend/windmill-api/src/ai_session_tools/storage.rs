//! The workspace's object storage (its large file storage and secondary storages), through
//! the endpoints of the S3 file browser: what the caller may list, read, delete or move there
//! is exactly what the browser lets them do.

use serde_json::{json, Map, Value};

use super::images::{
    image_from_bytes, read_slot, too_large, unreadable, Attachment, Fit, Unattached,
    MAX_SOURCE_BYTES, MODEL_FIT,
};
use super::pdf::{self, PdfPages, Unread};
use super::workspace::{api_message, path_enc};
use super::{
    array, bool_arg, js_head, opt_str_arg, pretty, str_arg, with_query, Ctx, ToolDocument,
    ToolResult,
};

pub(super) const TOOLS: &[&str] = &[
    "list_s3_files",
    "read_s3_file",
    "query_s3_table",
    "delete_s3_file",
    "move_s3_file",
];

pub(super) async fn call(ctx: &Ctx<'_>, name: &str, args: &Value) -> ToolResult {
    if !ROUTES_MOUNTED {
        return Err(NO_OBJECT_STORAGE.to_string());
    }
    match name {
        "list_s3_files" => list_s3_files(ctx, args).await,
        "read_s3_file" => read_s3_file(ctx, args).await,
        "query_s3_table" => query_s3_table(ctx, args).await,
        "delete_s3_file" => delete_s3_file(ctx, args).await,
        "move_s3_file" => move_s3_file(ctx, args).await,
        _ => unreachable!("{name} is not a storage tool"),
    }
}

/// The object storage routes (`job_helpers`) are mounted only with these features.
const ROUTES_MOUNTED: bool = cfg!(all(feature = "private", feature = "parquet"));
const NO_OBJECT_STORAGE: &str = "object storage needs Windmill Enterprise Edition";
const DEFAULT_MAX_KEYS: u64 = 100;
const MAX_KEYS: u64 = 500;
/// Bytes of a text file the preview endpoint is asked for.
const PREVIEW_BYTES: u64 = 32 * 1024;
/// A listing or a read as the model reads it, under the MCP runner's cap
/// (`MAX_TOOL_RESULT_BYTES`), which cuts a longer result mid-JSON.
const RESULT_BUDGET: usize = 48 * 1024;
/// Kept free for the note a preview adds once it is cut.
const NOTE_ROOM: usize = 2048;
const TABLE_PREVIEW_ROWS: usize = 50;
const MAX_CELL_CHARS: usize = 1000;
const DEFAULT_QUERY_ROWS: u64 = 50;
const MAX_QUERY_ROWS: u64 = 500;
/// Kept free beside a PDF's text for its page count, range and document fields.
const PDF_FIELDS_ROOM: usize = 512;
const QUERY_HINT: &str = "Filter, sort or page it with query_s3_table.";
/// The object storage files the frontend draws as an image (its `isS3ImageKey`).
const IMAGE_EXTENSIONS: [&str; 5] = [".png", ".jpg", ".jpeg", ".gif", ".webp"];

/// `None` for the primary storage, however it was named.
fn storage_arg(args: &Value) -> Option<&str> {
    opt_str_arg(args, "storage").filter(|s| !s.is_empty() && *s != "_default_")
}

/// The listing endpoint takes a folder as empty or `/`-terminated.
fn folder_prefix(prefix: Option<&str>) -> String {
    let prefix = prefix.unwrap_or_default().trim_start_matches('/');
    if prefix.is_empty() || prefix.ends_with('/') {
        prefix.to_string()
    } else {
        format!("{prefix}/")
    }
}

/// An S3 object as scripts and flows take it: `{ s3, storage? }`.
fn s3_object(key: &Value, storage: Option<&str>) -> Map<String, Value> {
    let mut object = Map::new();
    object.insert("s3".into(), key.clone());
    if let Some(storage) = storage {
        object.insert("storage".into(), storage.into());
    }
    object
}

async fn list_s3_files(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let storage = storage_arg(args);
    let prefix = folder_prefix(opt_str_arg(args, "prefix"));
    let page_token = opt_str_arg(args, "page_token");
    let mut max_keys = args
        .get("max_keys")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_MAX_KEYS)
        .clamp(1, MAX_KEYS);
    let storages = if prefix.is_empty() && page_token.is_none() {
        Some(
            ctx.get(&ctx.ws("workspaces/get_secondary_storage_names"))
                .await?,
        )
    } else {
        None
    };
    // The page token is sealed by the server, so a page cut short could not resume after
    // its last kept key: a page over the result budget is asked again with fewer keys.
    loop {
        let path = with_query(
            ctx.ws("job_helpers/list_stored_files_paged"),
            &[
                ("prefix", Some(&prefix)),
                ("max_keys", Some(&max_keys.to_string())),
                ("page_token", page_token),
                ("storage", storage),
            ],
        );
        let page = ctx.get(&path).await?;
        let text = pretty(&listing(
            storage,
            &prefix,
            &page,
            storages.clone(),
            ctx.auth.is_admin,
        ));
        if text.len() <= RESULT_BUDGET || max_keys == 1 {
            return Ok(text);
        }
        max_keys = (max_keys * RESULT_BUDGET as u64 / text.len() as u64).clamp(1, max_keys - 1);
    }
}

fn listing(
    storage: Option<&str>,
    prefix: &str,
    page: &Value,
    storages: Option<Value>,
    is_admin: bool,
) -> Value {
    let folders: Vec<Value> = array(page.get("folders"))
        .iter()
        .filter_map(|f| f.get("prefix").cloned())
        .collect();
    let files: Vec<Value> = array(page.get("files"))
        .iter()
        .map(|f| {
            let mut file = s3_object(&f["key"], storage);
            file.insert("size".into(), f["size"].clone());
            file.insert("last_modified".into(), f["last_modified"].clone());
            Value::Object(file)
        })
        .collect();
    let empty = folders.is_empty() && files.is_empty();
    let mut out = Map::new();
    if let Some(storage) = storage {
        out.insert("storage".into(), storage.into());
    }
    out.insert("prefix".into(), prefix.into());
    out.insert("folders".into(), folders.into());
    out.insert("files".into(), files.into());
    if let Some(token) = page.get("next_page_token").filter(|t| t.is_string()) {
        out.insert("next_page_token".into(), token.clone());
    }
    if let Some(storages) = storages {
        out.insert("storages".into(), storages);
    }
    if empty {
        // The browser drops what the user may not list, so an empty folder and a refused
        // one look the same to anyone but an admin.
        let note = if is_admin {
            "Nothing here: the folder is empty or does not exist."
        } else {
            "Nothing listed: the folder is empty or does not exist, or this user may not list it. Listing needs workspace admin, storage set as public, or a storage permission rule granting it; tell the user that rather than concluding the storage is empty."
        };
        out.insert("note".into(), note.into());
    }
    Value::Object(out)
}

async fn read_s3_file(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let key = str_arg(args, "s3")?;
    let storage = storage_arg(args);
    let file = [("file_key", Some(key)), ("storage", storage)];
    let meta = ctx
        .get(&with_query(ctx.ws("job_helpers/load_file_metadata"), &file))
        .await?;
    let size = meta["size_in_bytes"].as_u64().unwrap_or(0);
    let mut out = s3_object(&key.into(), storage);
    out.insert("size".into(), meta["size_in_bytes"].clone());
    out.insert("last_modified".into(), meta["last_modified"].clone());
    let download = with_query(ctx.ws("job_helpers/download_s3_file"), &file);
    if let Some(link) = ctx.link(&format!("/api{download}")) {
        out.insert("link".into(), link.into());
    }
    if let Some(endpoint) = table_endpoint(key) {
        read_table(ctx, &mut out, key, storage, size, endpoint).await?;
    } else if is_pdf_key(key) {
        read_pdf_pages(ctx, args, key, &download, &mut out).await?;
    } else if has_image_extension(key) {
        let note = attach_image(ctx, key, storage).await;
        out.insert("image".into(), note.into());
    } else {
        read_text(ctx, &mut out, key, storage, size).await?;
    }
    Ok(pretty(&Value::Object(out)))
}

/// The text of a range of a PDF's pages, and for a model that reads documents, those pages
/// as a PDF of their own.
async fn read_pdf_pages(
    ctx: &Ctx<'_>,
    args: &Value,
    key: &str,
    download: &str,
    out: &mut Map<String, Value>,
) -> Result<(), String> {
    // A model asking for one page often sends it as a number.
    let pages = match args.get("pages") {
        Some(Value::Number(page)) => Some(page.to_string()),
        _ => opt_str_arg(args, "pages").map(str::to_string),
    };
    let pages = pdf::parse_pages(pages.as_deref())?;
    let budget = room(out).saturating_sub(PDF_FIELDS_ROOM);
    let read = pdf::read_pdf(ctx, download, pages, budget, ctx.reads_documents()).await;
    let usage = match read {
        Err(Unread::Refused(error)) => return Err(error),
        Err(Unread::Skipped { key, why }) => {
            out.insert("content".into(), format!("Not read: {why}.").into());
            key
        }
        Ok(read) => {
            let PdfPages { page_count, first, last, .. } = read;
            let span = |first: u32, last: u32| match first == last {
                true => first.to_string(),
                false => format!("{first}-{last}"),
            };
            out.insert("page_count".into(), page_count.into());
            out.insert("pages".into(), span(first, last).into());
            let has_text = !read.text.is_empty();
            if has_text {
                out.insert("text".into(), read.text.into());
            }
            let mut note = match first == last {
                true => format!("Page {first} of {page_count}."),
                false => format!("Pages {first}-{last} of {page_count}."),
            };
            if last < page_count {
                let next = span(last + 1, (last + pdf::MAX_PAGES).min(page_count));
                note.push_str(&format!(" Continue with pages: \"{next}\"."));
            }
            for line in read.notes {
                note.push(' ');
                note.push_str(&line);
            }
            match read.document {
                Some(Ok(document)) => {
                    use base64::Engine;
                    let name = key.rsplit('/').next().unwrap_or(key).to_string();
                    ctx.documents.lock().unwrap().push(ToolDocument {
                        data: base64::engine::general_purpose::STANDARD.encode(document),
                        mime_type: "application/pdf",
                        name,
                        uri: ctx.page_url(&format!("/api{download}")),
                    });
                    out.insert("document".into(), "attached".into());
                    windmill_common::feature_usage::log_feature_usage(
                        "ai_session",
                        "read_pdf",
                        "document",
                    );
                }
                Some(Err(why)) => {
                    out.insert("document".into(), format!("not attached: {why}").into());
                }
                None => {}
            }
            out.insert("note".into(), note.into());
            if has_text {
                "text"
            } else {
                "no_text"
            }
        }
    };
    windmill_common::feature_usage::log_feature_usage("ai_session", "read_pdf", usage);
    Ok(())
}

/// A table file as the result card and the S3 file browser show it: rows parsed by the
/// server, with typed columns.
async fn read_table(
    ctx: &Ctx<'_>,
    out: &mut Map<String, Value>,
    key: &str,
    storage: Option<&str>,
    size: u64,
    endpoint: &str,
) -> Result<(), String> {
    let preview = ctx
        .get(&with_query(
            ctx.ws(&format!("job_helpers/{endpoint}/{}", path_enc(key))),
            &[
                ("limit", Some(&TABLE_PREVIEW_ROWS.to_string())),
                ("storage", storage),
            ],
        ))
        .await;
    match preview {
        Ok(preview) => {
            if let Some(separator) = preview.get("csv_separator").filter(|s| s.is_string()) {
                out.insert("csv_separator".into(), separator.clone());
            }
            let rows = array(preview.get("rows"));
            fit_table(
                out,
                array(preview.get("columns")),
                array(preview.get("column_types")),
                rows,
                0,
                rows.len() == TABLE_PREVIEW_ROWS,
            );
            add_note(out, QUERY_HINT);
            Ok(())
        }
        // A CSV the table reader refuses, with ragged rows or a stray quote, still has text
        // to show.
        Err(e) if endpoint == "load_csv_preview" => {
            out.insert("table".into(), format!("not read as a table: {e}").into());
            read_text(ctx, out, key, storage, size).await
        }
        Err(e) => Err(e),
    }
}

/// Attaches the image for the model as `get_run` attaches a run's, one past the model's
/// limits as a JPEG copy, and returns the result's note on it.
async fn attach_image(ctx: &Ctx<'_>, key: &str, storage: Option<&str>) -> String {
    if !ctx.reads_images() {
        return "not attached: the model cannot read images".to_string();
    }
    match read_s3_image(ctx, key, storage, MODEL_FIT).await {
        Ok(Attachment { image, copy }) => {
            ctx.images.lock().unwrap().push(image);
            copy.map_or("attached".to_string(), |copy| format!("attached as {copy}"))
        }
        Err(Unattached { why, .. }) => format!("not attached: {why}"),
    }
}

/// A file of the workspace's object storage, read as the caller through the route the run
/// page previews it with, so the same storage permission rules apply.
pub(super) async fn read_s3_image(
    ctx: &Ctx<'_>,
    key: &str,
    storage: Option<&str>,
    fit: Fit,
) -> Result<Attachment, Unattached> {
    if !ROUTES_MOUNTED {
        return Err(unreadable(NO_OBJECT_STORAGE.to_string()));
    }
    let route = with_query(
        ctx.ws("job_helpers/load_image_preview"),
        &[("file_key", Some(key)), ("storage", storage)],
    );
    let slot = read_slot().await?;
    match ctx.get_bytes(&route, MAX_SOURCE_BYTES).await {
        Ok(Some(bytes)) => image_from_bytes(bytes.into(), Some(slot), fit).await,
        Ok(None) => Err(too_large()),
        Err(error) => Err(unreadable(format!(
            "object storage answered: {}",
            js_head(api_message(&error), 300)
        ))),
    }
}

/// The start of a text file, or why the tool shows none.
async fn read_text(
    ctx: &Ctx<'_>,
    out: &mut Map<String, Value>,
    key: &str,
    storage: Option<&str>,
    size: u64,
) -> Result<(), String> {
    let (preview, length) = text_preview(ctx, key, storage, size).await?;
    match preview["content"].as_str() {
        Some(content) => {
            out.insert("content_type".into(), preview["content_type"].clone());
            fit_text(out, content, length < size);
        }
        None => {
            // The endpoint's "Preview is not available" reads to a model as if the user could
            // not see the file either, even while it is open in the side panel.
            let reason = match preview["msg"].as_str() {
                Some(m) if m.starts_with("Preview is not available") => {
                    "it does not read files with this extension"
                }
                Some(m) => m,
                None => "the server returned no content",
            };
            out.insert(
                "content".into(),
                format!("Not read by this tool: {reason}.").into(),
            );
        }
    }
    Ok(())
}

/// The preview endpoint's answer for the start of a file, and the bytes it covers. The
/// endpoint decodes text strictly, so a cut inside a multi-byte character fails the whole
/// preview; a UTF-8 character ends within the 3 bytes before the cut.
async fn text_preview(
    ctx: &Ctx<'_>,
    key: &str,
    storage: Option<&str>,
    size: u64,
) -> Result<(Value, u64), String> {
    let first = size.min(PREVIEW_BYTES);
    let mut length = first;
    loop {
        let preview = ctx
            .get(&with_query(
                ctx.ws("job_helpers/load_file_preview"),
                &[
                    ("file_key", Some(key)),
                    ("storage", storage),
                    ("file_size_in_bytes", Some(&size.to_string())),
                    ("read_bytes_from", Some("0")),
                    ("read_bytes_length", Some(&length.to_string())),
                ],
            ))
            .await?;
        let retry = preview["msg"]
            .as_str()
            .is_some_and(|m| m.ends_with("File encoding is not supported"))
            && length < size
            && first - length < 3;
        if !retry {
            return Ok((preview, length));
        }
        length -= 1;
    }
}

/// The endpoint that reads a table file, by its extension in any case, as the frontend's
/// `serverTableFormat` picks it. The CSV one sniffs the delimiter and reads newline-delimited
/// JSON by extension.
fn table_endpoint(key: &str) -> Option<&'static str> {
    match key.rsplit_once('.')?.1.to_lowercase().as_str() {
        "parquet" => Some("load_parquet_preview"),
        "csv" | "tsv" | "jsonl" | "ndjson" => Some("load_csv_preview"),
        _ => None,
    }
}

async fn query_s3_table(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let key = str_arg(args, "s3")?;
    let storage = storage_arg(args);
    let endpoint = table_endpoint(key).ok_or_else(|| {
        format!("{key} is not a table: query_s3_table reads .csv, .tsv, .parquet, .jsonl and .ndjson files. Read it with read_s3_file.")
    })?;
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0);
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_QUERY_ROWS)
        .clamp(1, MAX_QUERY_ROWS);
    let selection = selection_params(args, storage)?;
    let mut params = selection.clone();
    if let Some(sort) = args.get("sort").filter(|s| !s.is_null()) {
        params.push(("sort_col", Some(str_arg(sort, "column")?.to_string())));
        params.push(("sort_desc", Some(bool_arg(sort, "desc").to_string())));
    }
    params.push(("offset", Some(offset.to_string())));
    // One row past the page says whether more rows match.
    params.push(("limit", Some((limit + 1).to_string())));
    let file = path_enc(key);
    let mut chunk = ctx
        .get(&query_path(
            ctx.ws(&format!("job_helpers/{endpoint}/{file}")),
            &params,
        ))
        .await?;
    let mut take = |field: &str| match chunk.get_mut(field).map(Value::take) {
        Some(Value::Array(values)) => values,
        _ => vec![],
    };
    let mut columns = take("columns");
    let mut column_types = take("column_types");
    let mut rows = take("rows");
    let more_rows = rows.len() as u64 > limit;
    rows.truncate(limit as usize);
    if let Some(wanted) = args
        .get("columns")
        .and_then(Value::as_array)
        .filter(|c| !c.is_empty())
    {
        project(&mut columns, &mut column_types, &mut rows, wanted)?;
    }

    let mut out = s3_object(&key.into(), storage);
    if bool_arg(args, "count") {
        let count = ctx
            .get(&query_path(
                ctx.ws(&format!("job_helpers/load_table_count/{file}")),
                &selection,
            ))
            .await?;
        out.insert("matching_rows".into(), count["count"].clone());
    }
    let shown = fit_table(&mut out, &columns, &column_types, &rows, offset, more_rows);
    if rows.is_empty() {
        add_note(
            &mut out,
            if offset > 0 {
                format!("No matching rows past offset {offset}.")
            } else {
                "No rows match.".to_string()
            },
        );
    }
    if shown < rows.len() || more_rows {
        out.insert("more".into(), json!({ "offset": offset + shown as u64 }));
    }
    Ok(pretty(&Value::Object(out)))
}

/// What selects the rows, sent alike to the rows and to their count.
fn selection_params(
    args: &Value,
    storage: Option<&str>,
) -> Result<Vec<(&'static str, Option<String>)>, String> {
    let filters = match args.get("filters") {
        None | Some(Value::Null) => None,
        Some(Value::Object(f)) if f.is_empty() => None,
        Some(f @ Value::Object(_)) => Some(f.to_string()),
        Some(_) => return Err("`filters` must be an object from column name to value.".into()),
    };
    Ok(vec![
        (
            "search_term",
            opt_str_arg(args, "search")
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        ),
        ("filters", filters),
        (
            "csv_separator",
            opt_str_arg(args, "csv_separator").map(str::to_string),
        ),
        (
            "csv_has_header",
            args.get("csv_has_header")
                .and_then(Value::as_bool)
                .map(|b| b.to_string()),
        ),
        ("storage", storage.map(str::to_string)),
    ])
}

fn query_path(path: String, params: &[(&str, Option<String>)]) -> String {
    let params: Vec<(&str, Option<&str>)> =
        params.iter().map(|(k, v)| (*k, v.as_deref())).collect();
    with_query(path, &params)
}

/// Keep the requested columns, in the order asked.
fn project(
    columns: &mut Vec<Value>,
    column_types: &mut Vec<Value>,
    rows: &mut [Value],
    wanted: &[Value],
) -> Result<(), String> {
    let mut indices = vec![];
    for name in wanted {
        let Some(i) = columns.iter().position(|c| c == name) else {
            let known: Vec<&str> = columns.iter().take(50).filter_map(Value::as_str).collect();
            let rest = columns.len().saturating_sub(known.len());
            return Err(format!(
                "Unknown column {name}. The columns are: {}{}.",
                known.join(", "),
                if rest > 0 {
                    format!(", and {rest} more")
                } else {
                    String::new()
                }
            ));
        };
        indices.push(i);
    }
    *column_types = indices
        .iter()
        .map(|&i| column_types.get(i).cloned().unwrap_or(Value::Null))
        .collect();
    *columns = indices.iter().map(|&i| columns[i].clone()).collect();
    let names: Vec<&str> = columns.iter().filter_map(Value::as_str).collect();
    for row in rows.iter_mut() {
        if let Value::Object(cells) = row {
            let kept: Map<String, Value> = names
                .iter()
                .filter_map(|&c| cells.get(c).map(|v| (c.to_string(), v.clone())))
                .collect();
            *cells = kept;
        }
    }
    Ok(())
}

fn add_note(out: &mut Map<String, Value>, note: impl Into<String>) {
    let note = note.into();
    let note = match out.get("note").and_then(Value::as_str) {
        Some(before) => format!("{before} {note}"),
        None => note,
    };
    out.insert("note".into(), note.into());
}

fn is_pdf_key(key: &str) -> bool {
    key.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("pdf"))
}

pub(super) fn has_image_extension(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    IMAGE_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
}

/// Bytes of `value` once pretty-printed `depth` levels deep in the result.
fn pretty_len(value: &Value, depth: usize) -> usize {
    let s = pretty(value);
    s.len() + s.matches('\n').count() * 2 * depth
}

/// Bytes of `c` JSON-escaped: a control byte escapes to six.
fn escaped_char_len(c: char) -> usize {
    match c {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        c if (c as u32) < 0x20 => 6,
        c => c.len_utf8(),
    }
}

pub(super) fn escaped_len(text: &str) -> usize {
    text.chars().map(escaped_char_len).sum()
}

/// The longest prefix of `text` whose JSON-escaped form fits in `max` bytes.
pub(super) fn cut_escaped(text: &str, max: usize) -> &str {
    let mut used = 0;
    for (i, c) in text.char_indices() {
        used += escaped_char_len(c);
        if used > max {
            return &text[..i];
        }
    }
    text
}

/// Room left in the result for one more field, its key and the note included.
fn room(out: &Map<String, Value>) -> usize {
    RESULT_BUDGET.saturating_sub(pretty_len(&Value::Object(out.clone()), 0) + NOTE_ROOM)
}

fn fit_text(out: &mut Map<String, Value>, content: &str, file_cut: bool) {
    let shown = cut_escaped(content, room(out));
    out.insert("preview".into(), shown.into());
    if file_cut || shown.len() < content.len() {
        out.insert("note".into(), "Only the start of the file.".into());
    }
}

/// The schema and rows of a table that fit the result; how many rows were kept. The schema
/// takes at most half the room, long strings are cut at any depth, and a first row too wide
/// on its own keeps its leading columns. `first_row` is the offset of `returned`, and
/// `more_rows` whether rows past it were left unread.
fn fit_table(
    out: &mut Map<String, Value>,
    columns: &[Value],
    column_types: &[Value],
    returned: &[Value],
    first_row: u64,
    more_rows: bool,
) -> usize {
    let schema_room = room(out) / 2;
    let mut used = 0;
    let mut listed = 0;
    for (i, column) in columns.iter().enumerate() {
        let mut pair = json!([column, column_types.get(i)]);
        cut_strings(&mut pair);
        used += pretty_len(&pair, 2);
        if used > schema_room {
            break;
        }
        listed += 1;
    }
    let cut = |values: &[Value]| {
        let mut values = values[..listed.min(values.len())].to_vec();
        values.iter_mut().for_each(|v| {
            cut_strings(v);
        });
        Value::Array(values)
    };
    out.insert("columns".into(), cut(columns));
    out.insert("column_types".into(), cut(column_types));
    let mut notes = vec![];
    if listed < columns.len() {
        notes.push(format!(
            "Only the first {listed} of {} columns are listed.",
            columns.len()
        ));
    }
    fit_rows(out, returned, columns.len(), notes, first_row, more_rows)
}

fn fit_rows(
    out: &mut Map<String, Value>,
    returned: &[Value],
    column_count: usize,
    mut notes: Vec<String>,
    first_row: u64,
    more_rows: bool,
) -> usize {
    let mut room = room(out);
    let mut cut_cells = false;
    let mut rows = vec![];
    let mut kept_columns = None;
    for row in returned {
        let mut row = row.clone();
        cut_cells |= cut_strings(&mut row);
        // A row sits two levels deep: 4 bytes of indent, then `,\n`.
        let cost = pretty_len(&row, 2) + 6;
        if cost <= room {
            room -= cost;
            rows.push(row);
            continue;
        }
        if rows.is_empty() {
            if let Value::Object(cells) = row {
                let mut kept = Map::new();
                for (column, cell) in cells {
                    // A field sits three levels deep: 6 bytes of indent, `": "` and `,\n`,
                    // with 2 more toward the row's own braces.
                    let cost = pretty_len(&json!(column), 0) + pretty_len(&cell, 3) + 12;
                    if cost > room {
                        break;
                    }
                    room -= cost;
                    kept.insert(column, cell);
                }
                kept_columns = Some(kept.len());
                rows.push(Value::Object(kept));
            }
        }
        break;
    }
    let shown = rows.len();
    if shown < returned.len() || more_rows {
        notes.push(match (first_row, shown) {
            (0, 1) => "The first row only.".to_string(),
            (0, n) => format!("The first {n} rows only."),
            (o, 1) => format!("Row {} only.", o + 1),
            (o, n) => format!("Rows {}-{} only.", o + 1, o + n as u64),
        });
    }
    if cut_cells {
        notes.push(format!(
            "Text longer than {MAX_CELL_CHARS} characters is cut."
        ));
    }
    if let Some(kept) = kept_columns {
        notes.push(format!(
            "The row keeps its first {kept} of {column_count} columns."
        ));
    }
    out.insert("rows".into(), rows.into());
    if !notes.is_empty() {
        out.insert("note".into(), notes.join(" ").into());
    }
    shown
}

/// Cut every string in `value` to `MAX_CELL_CHARS`; whether one was.
fn cut_strings(value: &mut Value) -> bool {
    match value {
        Value::String(s) => match s.char_indices().nth(MAX_CELL_CHARS) {
            Some((end, _)) => {
                s.truncate(end);
                true
            }
            None => false,
        },
        Value::Array(items) => items.iter_mut().fold(false, |cut, v| cut_strings(v) | cut),
        Value::Object(fields) => fields
            .values_mut()
            .fold(false, |cut, v| cut_strings(v) | cut),
        _ => false,
    }
}

fn in_storage(storage: Option<&str>) -> String {
    storage
        .map(|s| format!(" in storage `{s}`"))
        .unwrap_or_default()
}

async fn delete_s3_file(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let key = str_arg(args, "s3")?;
    let storage = storage_arg(args);
    ctx.delete(&with_query(
        ctx.ws("job_helpers/delete_s3_file"),
        &[("file_key", Some(key)), ("storage", storage)],
    ))
    .await?;
    Ok(format!("Deleted `{key}`{}.", in_storage(storage)))
}

async fn move_s3_file(ctx: &Ctx<'_>, args: &Value) -> ToolResult {
    let key = str_arg(args, "s3")?;
    let dest = str_arg(args, "dest_s3")?;
    if key == dest {
        return Err("`dest_s3` is the file's current key: nothing to move".to_string());
    }
    let storage = storage_arg(args);
    ctx.post(
        &with_query(
            ctx.ws("job_helpers/move_s3_file"),
            &[
                ("src_file_key", Some(key)),
                ("dest_file_key", Some(dest)),
                ("storage", storage),
            ],
        ),
        Value::Null,
    )
    .await?;
    Ok(format!("Moved `{key}` to `{dest}`{}.", in_storage(storage)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each listed file must stay an S3 object the session's other tools take as is.
    #[test]
    fn listing_returns_s3_objects() {
        let page = json!({
            "restricted_access": false,
            "folders": [{ "prefix": "charts/2026/", "name": "2026" }],
            "files": [{ "key": "charts/a.csv", "name": "a.csv", "size": 34, "last_modified": "2026-11-25T15:11:58Z" }],
            "next_page_token": "sealed"
        });
        assert_eq!(
            listing(Some("archive"), "charts/", &page, None, false),
            json!({
                "storage": "archive",
                "prefix": "charts/",
                "folders": ["charts/2026/"],
                "files": [{ "s3": "charts/a.csv", "storage": "archive", "size": 34, "last_modified": "2026-11-25T15:11:58Z" }],
                "next_page_token": "sealed"
            })
        );
    }

    /// The listing endpoint refuses a prefix without the trailing `/`, and no key starts
    /// with one.
    #[test]
    fn folder_prefix_is_relative_and_slash_terminated() {
        assert_eq!(folder_prefix(Some("/charts")), "charts/");
        assert_eq!(folder_prefix(Some("/")), "");
    }

    /// The preview endpoints return whole rows whatever length was asked, and escaping
    /// grows text: what bounds the result is its serialized size, which the MCP runner cuts.
    #[test]
    fn previews_stay_within_the_result_budget() {
        let file = || s3_object(&json!("big/file"), None);
        let fits = |out: Map<String, Value>| {
            let text = pretty(&Value::Object(out));
            assert!(text.len() <= RESULT_BUDGET, "{} bytes", text.len());
            serde_json::from_str::<Value>(&text).unwrap()
        };

        let mut out = file();
        fit_text(&mut out, &"\u{1}".repeat(PREVIEW_BYTES as usize), false);
        let shown = fits(out);
        assert_eq!(shown["note"], "Only the start of the file.");

        let wide: Map<String, Value> = (0..100)
            .map(|i| (format!("c{i}"), json!("x".repeat(1000))))
            .collect();
        let names: Vec<Value> = wide.keys().map(|k| json!(k)).collect();
        let types = vec![json!("Utf8"); 100];
        let mut out = file();
        let kept = fit_table(
            &mut out,
            &names,
            &types,
            &[Value::Object(wide.clone()), Value::Object(wide)],
            100,
            false,
        );
        let shown = fits(out);
        assert_eq!(kept, 1);
        assert_eq!(shown["rows"].as_array().unwrap().len(), 1);
        let note = shown["note"].as_str().unwrap();
        assert!(note.starts_with("Row 101 only."), "{note}");
        assert!(note.contains("of 100 columns."), "{note}");

        // The endpoint's schema arrays name every column, however many there are.
        let names: Vec<Value> = (0..2000).map(|i| json!(format!("{i:0>36}"))).collect();
        let types = vec![json!("Utf8"); 2000];
        let row: Map<String, Value> = names
            .iter()
            .map(|n| (n.as_str().unwrap().to_string(), json!("v")))
            .collect();
        let mut out = file();
        fit_table(&mut out, &names, &types, &[Value::Object(row)], 0, false);
        let shown = fits(out);
        assert!(shown["note"]
            .as_str()
            .unwrap()
            .contains("of 2000 columns are listed."));

        let nested = json!({ "id": 1, "tags": ["y".repeat(1_000_000)] });
        let mut out = file();
        fit_table(
            &mut out,
            &[json!("id"), json!("tags")],
            &[],
            &[nested],
            0,
            false,
        );
        let shown = fits(out);
        assert_eq!(
            shown["rows"][0]["tags"][0].as_str().unwrap().len(),
            MAX_CELL_CHARS
        );
    }

    /// The endpoints return every column, so `columns` is applied to what they return.
    #[test]
    fn table_columns_are_projected_in_the_order_asked() {
        let mut columns = vec![json!("id"), json!("name"), json!("amount")];
        let mut types = vec![json!("Int64"), json!("Utf8"), json!("Float64")];
        let mut rows = vec![
            json!({ "id": 1, "name": "a", "amount": 2.5 }),
            json!({ "id": 2 }),
        ];
        project(
            &mut columns,
            &mut types,
            &mut rows,
            &[json!("amount"), json!("id")],
        )
        .unwrap();
        assert_eq!(columns, vec![json!("amount"), json!("id")]);
        assert_eq!(types, vec![json!("Float64"), json!("Int64")]);
        assert_eq!(
            rows,
            vec![json!({ "amount": 2.5, "id": 1 }), json!({ "id": 2 })]
        );
        let err = project(&mut columns, &mut types, &mut rows, &[json!("nope")]).unwrap_err();
        assert_eq!(err, "Unknown column \"nope\". The columns are: amount, id.");
        assert_eq!(table_endpoint("a/b.NDJSON"), Some("load_csv_preview"));
        assert_eq!(table_endpoint("a/b.json"), None);
    }
}
