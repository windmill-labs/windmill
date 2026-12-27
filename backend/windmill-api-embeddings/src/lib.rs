#[cfg(feature = "embedding")]
use anyhow::{anyhow, Error, Result};
#[cfg(feature = "embedding")]
use std::{collections::HashMap, path::PathBuf, sync::Arc};
use windmill_common::utils::HTTP_CLIENT_PERMISSIVE as HTTP_CLIENT;
#[cfg(feature = "embedding")]
use windmill_common::DEFAULT_HUB_BASE_URL;
use windmill_common::HUB_BASE_URL;

use axum::{
    extract::{Path, Query},
    routing::get,
    Extension, Json, Router,
};
#[cfg(feature = "embedding")]
use candle_core::{Device, Tensor};
#[cfg(feature = "embedding")]
use candle_nn::VarBuilder;
#[cfg(feature = "embedding")]
use candle_transformers::models::bert::{BertModel, Config, DTYPE};
#[cfg(feature = "embedding")]
use hf_hub::api::tokio::ApiBuilder;
use serde::{Deserialize, Serialize};
#[cfg(feature = "embedding")]
use sqlx::{Pool, Postgres};
#[cfg(feature = "embedding")]
use tinyvector::{
    db::{Collection, Db, Embedding},
    similarity::Distance,
};
#[cfg(feature = "embedding")]
use tokenizers::Tokenizer;
#[cfg(feature = "embedding")]
use tokio::sync::RwLock;
use windmill_common::utils::http_get_from_hub;
use windmill_common::{db::DB, error::JsonResult};

#[cfg(feature = "embedding")]
use windmill_store::resources::ResourceType;

#[cfg(feature = "embedding")]
lazy_static::lazy_static! {
    pub static ref EMBEDDINGS_DB: Arc<RwLock<Option<EmbeddingsDb>>> = Arc::new(RwLock::new(None));
    static ref EMBEDDER: Arc<RwLock<Option<Embedder>>> = Arc::new(RwLock::new(None));
    /// Search queries the hub already embedded, so repeated searches don't each reach it.
    static ref HUB_QUERY_EMBEDDINGS: quick_cache::sync::Cache<String, Vec<f32>> = quick_cache::sync::Cache::new(1000);
    pub static ref HUB_EMBEDDINGS_PULLING_INTERVAL_SECS: u64 = std::env::var("HUB_EMBEDDINGS_PULLING_INTERVAL_SECS").ok().map(|x| x.parse::<u64>().ok()).flatten().unwrap_or(3600 * 24);
    // On a failed init/refresh we retry after this short interval instead of the
    // full pulling interval, so a transient startup error doesn't leave the
    // embeddings DB uninitialized for a whole day.
    pub static ref HUB_EMBEDDINGS_RETRY_INTERVAL_SECS: u64 = std::env::var("HUB_EMBEDDINGS_RETRY_INTERVAL_SECS").ok().map(|x| x.parse::<u64>().ok()).flatten().unwrap_or(60);
    pub static ref RESOURCE_TYPE_EMBEDDINGS_CHECK_INTERVAL_SECS: u64 = std::env::var("RESOURCE_TYPE_EMBEDDINGS_CHECK_INTERVAL_SECS").ok().map(|x| x.parse::<u64>().ok()).flatten().unwrap_or(60);
}

#[derive(Deserialize)]
struct HubScriptsQuery {
    text: String,
    limit: Option<i64>,
    kind: Option<String>,
    app: Option<String>,
    /// A role's Hub list, `{"<integration>" | "*": "none" | "read" | "write"}`, for a picker that
    /// offers only the scripts that role may use.
    allowed: Option<String>,
}

/// What a script search may return. `allowed` (integrations lowercased) is applied inside the
/// similarity search, so scripts the role cannot use take no place in the top results or the
/// score cut: filtering them out afterwards could leave nothing.
#[derive(Default)]
struct ScriptFilter {
    kind: Option<String>,
    app: Option<String>,
    allowed: Option<windmill_common::roles::HubAllowance>,
}

impl ScriptFilter {
    fn admits(&self, kind: &str, app: &str, read_only: bool) -> bool {
        self.kind.as_deref().is_none_or(|k| k == kind)
            && self.app.as_deref().is_none_or(|a| a == app)
            && self
                .allowed
                .as_ref()
                .is_none_or(|allowed| allowed.allows(app, read_only))
    }
}

#[derive(Serialize)]
pub struct HubScriptResult {
    ask_id: i64,
    id: i64,
    version_id: i64,
    summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    app: String,
    kind: String,
    read_only: bool,
    score: f32,
}

/// Tells the pickers which search answered, so they can say when it only matched words. Read by
/// `hubSearchMode.ts` in the frontend.
const HUB_SEARCH_HEADER: &str = "x-windmill-hub-search";

async fn query_hub_scripts(
    Extension(db): Extension<DB>,
    Query(query): Query<HubScriptsQuery>,
) -> windmill_common::error::Result<(
    [(&'static str, &'static str); 1],
    Json<Vec<HubScriptResult>>,
)> {
    let allowed = query
        .allowed
        .map(|a| {
            serde_json::from_str::<windmill_common::roles::HubAllowance>(&a).map_err(|e| {
                windmill_common::error::Error::BadRequest(format!(
                    "`allowed` must be \"all\" or map integrations to \"none\", \"read\" or \"write\": {e}"
                ))
            })
        })
        .transpose()?;
    let filter = ScriptFilter { kind: query.kind, app: query.app, allowed };

    #[cfg(feature = "embedding")]
    if let Some((mode, results)) = search_hub_index(&query.text, query.limit, &filter).await {
        return Ok(([(HUB_SEARCH_HEADER, mode)], Json(results)));
    }
    let scripts = list_hub_scripts(&db).await?;
    let results = match_hub_scripts_by_text(&scripts, &query.text, query.limit, &filter);
    Ok(([(HUB_SEARCH_HEADER, "text")], Json(results)))
}

/// The search over the index of the configured hub's scripts, `None` without one.
#[cfg(feature = "embedding")]
async fn search_hub_index(
    text: &str,
    limit: Option<i64>,
    filter: &ScriptFilter,
) -> Option<(&'static str, Vec<HubScriptResult>)> {
    let hub = (**HUB_BASE_URL.load()).clone();
    let indexes_hub = |db: &EmbeddingsDb| db.scripts_hub.as_deref() == Some(hub.as_str());
    if !EMBEDDINGS_DB.read().await.as_ref().is_some_and(indexes_hub) {
        return None;
    }
    let embedder = EMBEDDER.read().await.clone()?;
    // Embedded outside the index lock: a slow hub must not hold up a refill waiting for the
    // write lock, and with it every search queued behind that refill.
    let embedded = embedder.embed(text).await;
    let guard = EMBEDDINGS_DB.read().await;
    let embeddings_db = guard.as_ref().filter(|db| indexes_hub(db))?;
    match embedded.and_then(|vector| embeddings_db.rank_hub_scripts(&vector, limit, filter)) {
        Ok(results) => Some(("semantic", results)),
        Err(e) => {
            // The hub that embeds the queries is unreachable, so listing its scripts would
            // fail too: the index holds the same script metadata.
            tracing::warn!("Semantic hub search failed, matching words in the index: {e:#}");
            Some((
                "text",
                embeddings_db.match_hub_scripts_by_text(text, limit, filter),
            ))
        }
    }
}

#[derive(Deserialize)]
struct ListedHubScript {
    ask_id: i64,
    id: i64,
    version_id: i64,
    summary: String,
    description: Option<String>,
    app: String,
    kind: String,
    #[serde(default)]
    read_only: bool,
}

const LISTED_HUB_SCRIPTS_TTL: std::time::Duration = std::time::Duration::from_secs(60);

lazy_static::lazy_static! {
    /// The hub's scripts, most viewed first, with the hub they came from. A picker searches on
    /// every pause in typing, so the list is read once a minute rather than once a search.
    static ref LISTED_HUB_SCRIPTS: std::sync::Mutex<Option<(String, std::time::Instant, std::sync::Arc<Vec<ListedHubScript>>)>> =
        std::sync::Mutex::new(None);
}

async fn list_hub_scripts(
    db: &DB,
) -> windmill_common::error::Result<std::sync::Arc<Vec<ListedHubScript>>> {
    use windmill_common::error::Error;

    #[derive(Deserialize)]
    struct TopScripts {
        asks: Vec<ListedHubScript>,
    }

    let hub = (**HUB_BASE_URL.load()).clone();
    if let Some((from, at, scripts)) = LISTED_HUB_SCRIPTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        if *from == hub && at.elapsed() < LISTED_HUB_SCRIPTS_TTL {
            return Ok(scripts.clone());
        }
    }
    let response = http_get_from_hub(
        &HTTP_CLIENT,
        &format!("{hub}/scripts/top"),
        false,
        // The hub answers 50 scripts when no limit is given.
        Some(vec![("limit", "100000".to_string())]),
        Some(db),
    )
    .await?;
    if !response.status().is_success() {
        return Err(Error::internal_err(format!(
            "The hub at {hub} answered {} when asked for its scripts",
            response.status()
        )));
    }
    let listed: TopScripts = response.json().await.map_err(|e| {
        Error::internal_err(format!("Failed to parse the scripts listed by {hub}: {e}"))
    })?;
    let scripts = std::sync::Arc::new(listed.asks);
    *LISTED_HUB_SCRIPTS.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((hub, std::time::Instant::now(), scripts.clone()));
    Ok(scripts)
}

/// Serves the search when there is no index of the configured hub's scripts: a build without the
/// `embedding` feature, an instance that cannot load the model, or a private hub that serves no
/// embeddings. `scripts` come most viewed first, which breaks ties.
fn match_hub_scripts_by_text(
    scripts: &[ListedHubScript],
    text: &str,
    limit: Option<i64>,
    filter: &ScriptFilter,
) -> Vec<HubScriptResult> {
    let words = search_words(text);
    let mut ranked: Vec<(f32, &ListedHubScript)> = scripts
        .iter()
        .filter(|s| filter.admits(&s.kind, &s.app, s.read_only))
        .map(|s| {
            let name = format!("{} {}", s.app, s.summary);
            let description = s.description.as_deref().unwrap_or_default();
            // A query that names the app ("zendesk") ranks its scripts above another app's that
            // share a verb ("Open a support ticket").
            // A word inside the app's name counts only when it is most of it: "postgres" names
            // `postgresql`, "post" does not, nor "send" `resend`.
            let app = s.app.to_lowercase();
            let app_words = words
                .iter()
                .filter(|w| {
                    let score = word_score(w, &app);
                    score == 2.0 || (score > 0.0 && w.len() * 3 > app.len() * 2)
                })
                .count();
            (
                text_match_score(&words, &name, description) + app_words as f32,
                s,
            )
        })
        // One common word of a long query ("send") says nothing about a script.
        .filter(|(score, _)| *score > 0.0 && *score * 2.0 >= words.len() as f32)
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    // Half the best score keeps a script that has every word in its description only, and drops
    // those sharing one word of a longer query.
    let mut ranked = trim_to_top_score(ranked, 0.5, |r| r.0);
    ranked.truncate(limit.unwrap_or(10).max(0) as usize);
    ranked
        .into_iter()
        .map(|(score, s)| HubScriptResult {
            ask_id: s.ask_id,
            id: s.id,
            version_id: s.version_id,
            summary: s.summary.clone(),
            description: s.description.clone().filter(|d| !d.is_empty()),
            app: s.app.clone(),
            kind: s.kind.clone(),
            read_only: s.read_only,
            score,
        })
        .collect()
}

/// The query's words, without the ones that say nothing about a script or a type: as a name
/// part, "a" and "to" match half the hub. A query of only such words keeps them.
fn search_words(text: &str) -> Vec<String> {
    const FILLER: &[&str] = &[
        "a", "an", "the", "to", "of", "in", "on", "for", "with", "and", "or", "from", "into", "by",
        "at", "my", "me", "i", "is", "it", "its", "this", "that", "using", "via", "how",
    ];
    let mut words: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    let mut seen = std::collections::HashSet::new();
    words.retain(|w| seen.insert(w.clone()));
    if words.iter().any(|w| !FILLER.contains(&w.as_str())) {
        words.retain(|w| !FILLER.contains(&w.as_str()));
    }
    words
}

/// The word with a plural or verb ending taken off, so "tweets" finds "Tweet" and "sending"
/// finds "send". The stem keeps at least 3 letters, 4 for "-ing", "-ed" and "-ies": "string" is
/// no "str".
fn word_stem(word: &str) -> Option<&str> {
    let stem = if let Some(stem) = word.strip_suffix("ing").filter(|s| s.len() >= 4) {
        stem
    } else if let Some(stem) = word.strip_suffix("ed").filter(|s| s.len() >= 4) {
        stem
    } else if let Some(stem) = word.strip_suffix("ies").filter(|s| s.len() >= 4) {
        // "entries" -> "entr", which still finds "entry"; "series" is not "ser".
        stem
    } else if word.ends_with("ss") {
        return None;
    } else {
        word.strip_suffix('s').filter(|s| s.len() >= 3)?
    };
    Some(stem)
}

#[derive(Deserialize)]
struct ResourceTypesQuery {
    text: String,
    limit: Option<i64>,
}

#[derive(Serialize)]
pub struct ResourceTypeResult {
    name: String,
    score: f32,
    schema: Option<serde_json::Value>,
}

/// Drop results whose score falls more than `max_relative_drop` below the best
/// match, so a strong hit isn't diluted by weakly-related entries that merely
/// clear the similarity floor. Expects `results` sorted by descending score and
/// a positive top score (guaranteed by the caller's similarity threshold).
fn trim_to_top_score<T>(
    results: Vec<T>,
    max_relative_drop: f32,
    score: impl Fn(&T) -> f32,
) -> Vec<T> {
    if results.len() <= 1 {
        return results;
    }
    let top_score = score(&results[0]);
    results
        .into_iter()
        .take_while(|r| (top_score - score(r)) / top_score <= max_relative_drop)
        .collect()
}
async fn query_resource_types(
    Extension(db): Extension<DB>,
    Query(query): Query<ResourceTypesQuery>,
    Path(w_id): Path<String>,
) -> JsonResult<Vec<ResourceTypeResult>> {
    #[cfg(feature = "embedding")]
    if EMBEDDINGS_DB.read().await.is_some() {
        if let Some(embedder) = EMBEDDER.read().await.clone() {
            // Outside the index lock, as for the hub scripts.
            match embedder.embed(&query.text).await {
                Ok(vector) => {
                    if let Some(embeddings_db) = EMBEDDINGS_DB.read().await.as_ref() {
                        return Ok(Json(embeddings_db.rank_resource_types(
                            &w_id,
                            &vector,
                            query.limit,
                        )?));
                    }
                }
                Err(e) => {
                    tracing::warn!("Semantic resource type search failed, using text search: {e:#}")
                }
            }
        }
    }
    Ok(Json(
        match_resource_types_by_text(&db, &w_id, &query.text, query.limit).await?,
    ))
}

/// Serves the search when there is no embeddings index: a build without the `embedding`
/// feature, or one whose index never loaded (air-gapped, `DISABLE_EMBEDDING`). The AI chat
/// has no other way to read the instance's resource types.
async fn match_resource_types_by_text(
    db: &DB,
    w_id: &str,
    text: &str,
    limit: Option<i64>,
) -> windmill_common::error::Result<Vec<ResourceTypeResult>> {
    let words = search_words(text);
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT workspace_id, name, description FROM resource_type WHERE (workspace_id = $1 OR workspace_id = 'admins') AND NOT deprecated",
    )
    .bind(w_id)
    .fetch_all(db)
    .await?;

    let mut ranked: Vec<(f32, String, String)> = rows
        .into_iter()
        .map(|(workspace_id, name, description)| {
            let score = text_match_score(&words, &name, description.as_deref().unwrap_or_default());
            (score, workspace_id, name)
        })
        .filter(|(score, _, _)| *score > 0.0)
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
    ranked.truncate(limit.unwrap_or(10).max(0) as usize);

    // Schemas are read for the kept rows only: a synced instance holds megabytes of them.
    let (workspaces, names): (Vec<&str>, Vec<&str>) = ranked
        .iter()
        .map(|(_, workspace_id, name)| (workspace_id.as_str(), name.as_str()))
        .unzip();
    let mut schemas: Vec<(String, String, Option<serde_json::Value>)> = sqlx::query_as(
        "SELECT workspace_id, name, schema FROM resource_type WHERE (workspace_id, name) IN (SELECT * FROM unnest($1::text[], $2::text[]))",
    )
    .bind(&workspaces)
    .bind(&names)
    .fetch_all(db)
    .await?;

    Ok(ranked
        .into_iter()
        .map(|(score, workspace_id, name)| {
            let schema = schemas
                .iter_mut()
                .find(|(w, n, _)| *w == workspace_id && *n == name)
                .and_then(|(_, _, schema)| schema.take());
            ResourceTypeResult { score, name, schema }
        })
        .collect())
}

/// A word found in the name counts more than one found in the description: names are what a
/// query for a service spells out. See [`word_score`] for how a word is found in a name.
fn text_match_score(words: &[String], name: &str, description: &str) -> f32 {
    let name = name.to_lowercase();
    let description = description.to_lowercase();
    words
        .iter()
        .map(|word| {
            let in_name = word_score(word, &name);
            if in_name > 0.0 {
                in_name
            } else if word.len() >= 3
                && (description.contains(word.as_str())
                    || word_stem(word).is_some_and(|stem| description.contains(stem)))
            {
                1.0
            } else {
                0.0
            }
        })
        .sum()
}

/// 2 for a whole part of the lowercased `name` (the parts punctuation and spaces separate), 1.5
/// for a word inside a part ("postgres" in `postgresql`, "sheets" in `gsheets`), so "post" ranks
/// a script posting something above `postgresql`. The word's stem counts like the word. A word
/// under 3 characters ("s3", "ai") would sit inside too many names, so it counts only whole.
fn word_score(word: &str, name: &str) -> f32 {
    let stem = word_stem(word);
    let is_part = |w: &str| {
        name.split(|c: char| !c.is_alphanumeric())
            .any(|part| part == w)
    };
    if is_part(word) || stem.is_some_and(is_part) {
        2.0
    } else if word.len() >= 3
        && (name.contains(word) || stem.is_some_and(|stem| name.contains(stem)))
    {
        1.5
    } else {
        0.0
    }
}

#[cfg(feature = "embedding")]
#[derive(Deserialize, Debug, Clone)]
struct HubScript {
    ask_id: i64,
    id: i64,
    version_id: i64,
    summary: String,
    // Nearly a fifth of hub scripts carry an explicit `"description": null`; a bare
    // String here fails the whole blob and takes hub search down with it.
    description: Option<String>,
    app: String,
    kind: String,
    // Absent from a Hub that predates the flag: the script then reads as one that can write.
    #[serde(default)]
    read_only: bool,
    embedding: Vec<f32>,
}

#[cfg(feature = "embedding")]
fn script_metadata(script: &HubScript) -> HashMap<String, String> {
    HashMap::from([
        ("ask_id".to_string(), script.ask_id.to_string()),
        ("summary".to_string(), script.summary.clone()),
        (
            "description".to_string(),
            script.description.clone().unwrap_or_default(),
        ),
        ("app".to_string(), script.app.clone()),
        ("kind".to_string(), script.kind.clone()),
        ("id".to_string(), script.id.to_string()),
        ("version_id".to_string(), script.version_id.to_string()),
        ("read_only".to_string(), script.read_only.to_string()),
    ])
}

#[cfg(feature = "embedding")]
fn script_result(metadata: &HashMap<String, String>, score: f32) -> Result<HubScriptResult> {
    let get = |k: &str| metadata.get(k).ok_or_else(|| anyhow!("no {k}"));
    Ok(HubScriptResult {
        ask_id: get("ask_id")?.parse()?,
        summary: get("summary")?.to_owned(),
        description: metadata
            .get("description")
            .filter(|d| !d.is_empty())
            .map(|d| d.to_owned()),
        app: get("app")?.to_owned(),
        kind: get("kind")?.to_owned(),
        id: get("id")?.parse()?,
        version_id: get("version_id")?.parse()?,
        read_only: metadata.get("read_only").is_some_and(|v| v == "true"),
        score,
    })
}

#[cfg(feature = "embedding")]
fn listed_hub_script(metadata: &HashMap<String, String>) -> Option<ListedHubScript> {
    let r = script_result(metadata, 0.0).ok()?;
    Some(ListedHubScript {
        ask_id: r.ask_id,
        id: r.id,
        version_id: r.version_id,
        summary: r.summary,
        description: r.description,
        app: r.app,
        kind: r.kind,
        read_only: r.read_only,
    })
}

#[cfg(feature = "embedding")]
fn rank_hub_scripts(
    collection: &Collection,
    query_embedding: &[f32],
    limit: Option<i64>,
    filter: &ScriptFilter,
) -> Result<Vec<HubScriptResult>> {
    let admits = |embedding: &Embedding| {
        embedding.metadata.as_ref().is_some_and(|m| {
            let field = |k: &str| m.get(k).map(String::as_str).unwrap_or_default();
            filter.admits(field("kind"), field("app"), field("read_only") == "true")
        })
    };

    let results = collection.get_similarity(
        query_embedding,
        limit.unwrap_or(10) as usize,
        Some(&admits),
        Some(0.8),
    );

    let results: Result<Vec<_>> = results
        .iter()
        .map(|r| {
            let metadata = r
                .embedding
                .metadata
                .as_ref()
                .ok_or(Error::msg("no metadata"))?;

            script_result(metadata, r.score)
        })
        .collect();

    Ok(trim_to_top_score(results?, 0.05, |r| r.score))
}

#[cfg(feature = "embedding")]
#[derive(Deserialize, Debug)]
struct HubResourceType {
    name: String,
    embedding: Vec<f32>,
}

#[cfg(feature = "embedding")]
pub struct ModelInstance {
    model: BertModel,
    tokenizer: Tokenizer,
}

#[cfg(feature = "embedding")]
const MODEL_REPO: &str = "thenlper/gte-small";
#[cfg(feature = "embedding")]
const MODEL_FILES: [&str; 3] = ["config.json", "tokenizer.json", "model.safetensors"];
/// Where the instance object store holds the model's files for servers that cannot reach
/// HuggingFace. The self-hosting docs give this path: keep them in step.
#[cfg(feature = "embedding")]
pub const MODEL_STORAGE_PREFIX: &str = "embedding_model/thenlper/gte-small";

/// Set once files copied from the instance object store fail to load: retrying would copy the
/// same bad files, so later attempts go to HuggingFace until the server restarts.
#[cfg(feature = "embedding")]
static SKIP_INSTANCE_STORAGE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(feature = "embedding")]
impl ModelInstance {
    async fn get_hf_file(
        repo_api: &hf_hub::api::tokio::ApiRepo,
        filename: &str,
    ) -> Result<PathBuf> {
        // HuggingFace downloads have no built-in retry: retry a transient network blip with
        // exponential backoff (1s, 2s, 4s, 8s, capped at 8s) up to MAX_ATTEMPTS times.
        const MAX_ATTEMPTS: u32 = 5;
        let mut attempt: u32 = 0;
        loop {
            attempt += 1;
            match repo_api.get(filename).await {
                Ok(path) => return Ok(path),
                Err(e) => {
                    if attempt >= MAX_ATTEMPTS {
                        return Err(anyhow!(
                            "Failed to get {} from hugging face after {} attempts: {}",
                            filename,
                            attempt,
                            e
                        ));
                    }
                    let delay_secs = 1u64 << (attempt - 1).min(3);
                    tracing::warn!(
                        "Failed to get {} from hugging face (attempt {}/{}): {}. Retrying in {}s...",
                        filename,
                        attempt,
                        MAX_ATTEMPTS,
                        e,
                        delay_secs
                    );
                    tokio::time::sleep(std::time::Duration::from_secs(delay_secs)).await;
                }
            }
        }
    }

    /// The image does not ship the model: a server downloads it on first start, into a folder a
    /// volume of its own can keep across restarts (one over the whole cache root would hide what
    /// each new image bakes in). `HF_HOME` overrides it, and `HF_ENDPOINT` points the download
    /// at a mirror.
    fn model_cache_dir() -> PathBuf {
        match std::env::var("HF_HOME") {
            Ok(home) => PathBuf::from(home).join("hub"),
            Err(_) => {
                PathBuf::from(&*windmill_common::worker::ROOT_CACHE_DIR).join("huggingface/hub")
            }
        }
    }

    /// The model's files, first from the local cache, then from the instance object store, where
    /// an operator can put them for servers that cannot reach HuggingFace, then from HuggingFace.
    /// Loaded first as a server would: a copy that fails to load is deleted rather than returned,
    /// so running it again fetches a new one.
    pub async fn load_model_files() -> Result<(PathBuf, PathBuf, PathBuf)> {
        Self::new().await?;
        Ok(Self::locate_model_files().await?.0)
    }

    /// Also tells whether this call copied the files from the instance object store.
    async fn locate_model_files() -> Result<((PathBuf, PathBuf, PathBuf), bool)> {
        let mut copied_from_storage = false;
        let cache_dir = Self::model_cache_dir();
        let hf_cache = hf_hub::Cache::new(cache_dir.clone()).model(MODEL_REPO.to_string());
        let storage_copy = Self::storage_copy_dir(&cache_dir);
        let files = match MODEL_FILES
            .iter()
            .map(|f| hf_cache.get(f))
            .collect::<Option<Vec<_>>>()
        {
            Some(files) => files,
            None => match MODEL_FILES
                .iter()
                .map(|f| Some(storage_copy.join(f)).filter(|p| p.is_file()))
                .collect::<Option<Vec<_>>>()
            {
                Some(files) => files,
                None => {
                    let from_storage =
                        if SKIP_INSTANCE_STORAGE.load(std::sync::atomic::Ordering::Relaxed) {
                            None
                        } else {
                            Self::copy_from_instance_storage(&storage_copy).await
                        };
                    match from_storage {
                        Some(files) => {
                            copied_from_storage = true;
                            files
                        }
                        None => Self::download_from_hf(&cache_dir).await?,
                    }
                }
            },
        };
        let [config, tokenizer, weights]: [PathBuf; 3] = files
            .try_into()
            .map_err(|_| anyhow!("expected the model's {} files", MODEL_FILES.len()))?;
        Ok(((config, tokenizer, weights), copied_from_storage))
    }

    fn storage_copy_dir(cache_dir: &std::path::Path) -> PathBuf {
        cache_dir.join("from-instance-storage").join(MODEL_REPO)
    }

    async fn download_from_hf(cache_dir: &std::path::Path) -> Result<Vec<PathBuf>> {
        let api = ApiBuilder::from_env()
            .with_cache_dir(cache_dir.to_path_buf())
            .build()?;
        let repo_api = api.model(MODEL_REPO.to_string());
        let mut files = Vec::with_capacity(MODEL_FILES.len());
        for f in MODEL_FILES {
            files.push(Self::get_hf_file(&repo_api, f).await?);
        }
        Ok(files)
    }

    /// `None` when there is no instance object store, or it lacks a file: the caller then
    /// downloads from HuggingFace. A file is renamed into place once written whole.
    #[cfg(feature = "parquet")]
    async fn copy_from_instance_storage(dir: &std::path::Path) -> Option<Vec<PathBuf>> {
        use windmill_object_store::object_store_reexports::{ObjectStoreError, Path};

        let store = windmill_object_store::get_object_store().await?;
        let mut files = Vec::with_capacity(MODEL_FILES.len());
        for f in MODEL_FILES {
            let key = format!("{MODEL_STORAGE_PREFIX}/{f}");
            let bytes = match store.get(&Path::from(key.as_str())).await {
                Ok(object) => object.bytes().await,
                Err(e) => Err(e),
            };
            let bytes = match bytes {
                Ok(bytes) => bytes,
                Err(ObjectStoreError::NotFound { .. }) => {
                    tracing::info!("No {key} in the instance object store, downloading the embedding model from HuggingFace");
                    return None;
                }
                Err(e) => {
                    tracing::warn!("Failed to read {key} from the instance object store, downloading the embedding model from HuggingFace: {e}");
                    return None;
                }
            };
            let path = dir.join(f);
            // Servers sharing the cache volume may copy at once: each writes its own file.
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or_default();
            let partial = dir.join(format!("{f}.{}.{nanos}.partial", std::process::id()));
            let written = async {
                tokio::fs::create_dir_all(dir).await?;
                tokio::fs::write(&partial, &bytes).await?;
                tokio::fs::rename(&partial, &path).await
            };
            if let Err(e) = written.await {
                tracing::warn!(
                    "Failed to write {} from the instance object store: {e}",
                    path.display()
                );
                return None;
            }
            files.push(path);
        }
        tracing::info!("Read the embedding model from the instance object store");
        Some(files)
    }

    #[cfg(not(feature = "parquet"))]
    async fn copy_from_instance_storage(_dir: &std::path::Path) -> Option<Vec<PathBuf>> {
        None
    }

    /// Writes the model's files to `dir` under the names the instance object store expects them
    /// at (`MODEL_STORAGE_PREFIX`), loading them first like a server does.
    pub async fn export_model_files(dir: &std::path::Path) -> Result<()> {
        let (config, tokenizer, weights) = Self::load_model_files().await?;
        tokio::fs::create_dir_all(dir).await?;
        for (name, from) in MODEL_FILES.iter().zip([config, tokenizer, weights]) {
            // An interrupted run must not leave a truncated file to be copied to the store.
            let partial = dir.join(format!("{name}.partial"));
            tokio::fs::copy(&from, &partial).await?;
            tokio::fs::rename(&partial, dir.join(name)).await?;
        }
        Ok(())
    }

    pub async fn new() -> Result<Self> {
        tracing::info!("Loading embedding model...");
        let (files, copied_from_storage) = Self::locate_model_files().await?;
        let loaded = Self::load(files.clone());
        if let Err(e) = &loaded {
            // The local copy always wins over the object store and HuggingFace: a bad one
            // (truncated, a git-lfs pointer) would fail every retry until removed by hand.
            for path in [&files.0, &files.1, &files.2] {
                let _ = tokio::fs::remove_file(path).await;
            }
            // Only a copy this attempt made says the store's files are bad: an older one may
            // have been damaged on disk since.
            if copied_from_storage {
                SKIP_INSTANCE_STORAGE.store(true, std::sync::atomic::Ordering::Relaxed);
                tracing::warn!(
                    "The embedding model files in the instance object store under {MODEL_STORAGE_PREFIX} failed to load ({e}): downloading from HuggingFace instead until the server restarts"
                );
            }
        }
        loaded
    }

    fn load(
        (config_filename, tokenizer_filename, weights_filename): (PathBuf, PathBuf, PathBuf),
    ) -> Result<Self> {
        let device = Device::Cpu;
        let config = std::fs::read_to_string(config_filename)?;
        let config: Config = serde_json::from_str(&config)?;
        let tokenizer = Tokenizer::from(
            Tokenizer::from_file(tokenizer_filename)
                .map_err(Error::msg)?
                .with_padding(None)
                .to_owned(),
        );

        let vb =
            unsafe { VarBuilder::from_mmaped_safetensors(&[weights_filename], DTYPE, &device)? };
        let model = BertModel::load(vb, &config)?;
        tracing::info!("Loaded embedding model");
        Ok(Self { model, tokenizer })
    }

    pub async fn create_embedding(self: Arc<Self>, sentence: &str) -> Result<Vec<f32>> {
        let sentence = sentence.to_owned();
        tokio::task::spawn_blocking(move || {
            let tokens = self
                .tokenizer
                .encode(sentence, true)
                .map_err(Error::msg)?
                .get_ids()
                .to_vec();

            let token_ids = Tensor::new(&tokens[..], &Device::Cpu)?.unsqueeze(0)?;
            let token_type_ids = token_ids.zeros_like()?;

            let embedding = self.model.forward(&token_ids, &token_type_ids, None)?;
            let embedding = (embedding.sum(1)? / embedding.dim(1)? as f64)?;
            let embedding = normalize_l2(&embedding)?;

            let embedding = embedding.get(0)?.to_vec1()?;

            Ok(embedding)
        })
        .await?
    }
}

/// What turns text into vectors. Read from `EMBEDDER` at each use rather than kept in the
/// index: the hub stands in only until the model loads here, then the local model takes over
/// without a refill, both producing vectors in the same space.
#[cfg(feature = "embedding")]
#[derive(Clone)]
enum Embedder {
    Local(Arc<ModelInstance>),
    /// The private hub embeds the texts. A last resort for an EE instance that cannot load the
    /// model, since it puts a hub request on every search the cache misses.
    Hub,
}

#[cfg(feature = "embedding")]
const HUB_PROBE_INTERVAL_SECS: u64 = 300;
/// The hub refuses more texts per request than this.
#[cfg(feature = "embedding")]
const HUB_EMBED_BATCH: usize = 64;
/// The hub refuses longer texts; the model reads no more than ~2000 characters anyway.
#[cfg(feature = "embedding")]
const HUB_EMBED_MAX_CHARS: usize = 4000;

#[cfg(feature = "embedding")]
impl Embedder {
    async fn embed(&self, text: &str) -> Result<Vec<f32>> {
        match self {
            Embedder::Local(model) => model.clone().create_embedding(text).await,
            Embedder::Hub => {
                if let Some(vector) = HUB_QUERY_EMBEDDINGS.get(text) {
                    return Ok(vector);
                }
                let vector = hub_embed(&[text.to_string()])
                    .await?
                    .pop()
                    .ok_or_else(|| anyhow!("the hub returned no embedding"))?;
                HUB_QUERY_EMBEDDINGS.insert(text.to_string(), vector.clone());
                Ok(vector)
            }
        }
    }

    async fn embed_all(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let mut vectors = Vec::with_capacity(texts.len());
        match self {
            Embedder::Local(model) => {
                for text in texts {
                    vectors.push(model.clone().create_embedding(text).await?);
                }
            }
            Embedder::Hub => {
                for chunk in texts.chunks(HUB_EMBED_BATCH) {
                    vectors.extend(hub_embed(chunk).await?);
                }
            }
        }
        Ok(vectors)
    }
}

/// Whether the hub can stand in for the model, asked once per failed model load.
#[cfg(feature = "embedding")]
async fn hub_embeds() -> bool {
    if !hub_may_embed(&HUB_BASE_URL.load()) {
        return false;
    }
    match hub_embed(&["hub search".to_string()]).await {
        Ok(_) => true,
        Err(e) => {
            tracing::info!("The hub cannot embed search queries either: {e:#}");
            false
        }
    }
}

/// Only an EE instance pointed at a private hub: the public hub cannot run the model.
#[cfg(feature = "embedding")]
fn hub_may_embed(hub: &str) -> bool {
    use windmill_common::ee_oss::{LICENSE_KEY_ID, LICENSE_KEY_VALID};
    // A CE build never sets a license key id.
    hub != DEFAULT_HUB_BASE_URL
        && !LICENSE_KEY_ID.load().is_empty()
        && LICENSE_KEY_VALID.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(feature = "embedding")]
async fn hub_embed(texts: &[String]) -> Result<Vec<Vec<f32>>> {
    let hub = (**HUB_BASE_URL.load()).clone();
    if !hub_may_embed(&hub) {
        return Err(anyhow!(
            "only an EE instance with a private hub can have the hub embed its searches"
        ));
    }
    let texts: Vec<String> = texts
        .iter()
        .map(|t| t.chars().take(HUB_EMBED_MAX_CHARS).collect())
        .collect();
    let mut request = HTTP_CLIENT
        .post(format!("{hub}/embeddings/compute"))
        .header("Accept", "application/json")
        .timeout(std::time::Duration::from_secs(30))
        .json(&serde_json::json!({ "texts": texts }));
    if let Some(secret) = (**windmill_common::utils::HUB_API_SECRET.load()).clone() {
        request = request.header("X-api-secret", secret);
    }
    let response = request.send().await?.error_for_status()?;
    #[derive(Deserialize)]
    struct HubEmbeddings {
        embeddings: Vec<Vec<f32>>,
    }
    let embeddings = response.json::<HubEmbeddings>().await?.embeddings;
    if embeddings.len() != texts.len() || embeddings.iter().any(|e| e.len() != 384) {
        return Err(anyhow!("the hub returned embeddings of the wrong shape"));
    }
    Ok(embeddings)
}

#[cfg(feature = "embedding")]
pub struct EmbeddingsDb {
    db: Db,
    /// The hub the scripts collection was filled from, `None` without one. The index outlives a
    /// change of `hub_base_url` whose refill fails, and must not answer for the new hub.
    scripts_hub: Option<String>,
    /// Kept from the last full fill, so the resource types can be re-indexed between fills
    /// without downloading the hub's embeddings again.
    hub_resource_type_embeddings: Arc<HashMap<String, Vec<f32>>>,
    /// The `resource_types_fingerprint` the resource types collection was built from.
    resource_types_fingerprint: Option<String>,
    /// See `ResourceTypeIndex::custom_vectors`.
    custom_resource_type_vectors: Arc<HashMap<String, Vec<f32>>>,
}

/// A built resource types collection, with what a later refresh needs to tell it is stale and
/// to reuse its vectors.
#[cfg(feature = "embedding")]
struct ResourceTypeIndex {
    fingerprint: Option<String>,
    embeddings: Vec<Embedding>,
    /// Vectors of the types the hub has none for, by the `name;description` they embed: a
    /// refresh runs the model only on types that are new or changed, not on every custom type.
    custom_vectors: Arc<HashMap<String, Vec<f32>>>,
}

#[cfg(feature = "embedding")]
impl EmbeddingsDb {
    fn empty() -> Self {
        Self {
            db: Db::new(),
            scripts_hub: None,
            hub_resource_type_embeddings: Arc::new(HashMap::new()),
            resource_types_fingerprint: None,
            custom_resource_type_vectors: Arc::new(HashMap::new()),
        }
    }

    async fn new(pg_db: &Pool<Postgres>, embedder: &Embedder) -> Result<Self> {
        let mut embeddings_db = Self::empty();
        embeddings_db.fill_db(pg_db, embedder).await?;
        Ok(embeddings_db)
    }

    /// The resource types alone, all embedded here, for when the full fill cannot download
    /// the hub's embeddings: an air-gapped instance, or a private hub serving none.
    async fn resource_types_only(pg_db: &Pool<Postgres>, embedder: &Embedder) -> Result<Self> {
        let mut embeddings_db = Self::empty();
        let index = resource_type_index(
            pg_db,
            embedder,
            &embeddings_db.hub_resource_type_embeddings,
            &embeddings_db.custom_resource_type_vectors,
        )
        .await?;
        embeddings_db.replace_resource_types(index)?;
        Ok(embeddings_db)
    }

    async fn fill_db(&mut self, pg_db: &Pool<Postgres>, embedder: &Embedder) -> Result<()> {
        if self.db.get_collection("scripts").is_some() {
            self.db.delete_collection("scripts")?;
        }

        self.db
            .create_collection("scripts".to_string(), 384, Distance::Cosine)?;

        let hub_base_url = (**HUB_BASE_URL.load()).clone();

        let response = match hub_base_url.as_str() {
            DEFAULT_HUB_BASE_URL => {
                let response = HTTP_CLIENT
                    .get("https://bucket.windmillhub.com/embeddings/scripts_embeddings.json")
                    .send()
                    .await;

                if response.is_err() || response.as_ref().unwrap().error_for_status_ref().is_err() {
                    tracing::warn!("Failed to get scripts embeddings from bucket, trying hub...");
                    http_get_from_hub(
                        &HTTP_CLIENT,
                        &format!("{}/scripts/embeddings", hub_base_url),
                        false,
                        None,
                        Some(pg_db),
                    )
                    .await?
                } else {
                    response.unwrap()
                }
            }
            _ => {
                http_get_from_hub(
                    &HTTP_CLIENT,
                    &format!("{}/scripts/embeddings", hub_base_url),
                    false,
                    None,
                    Some(pg_db),
                )
                .await?
            }
        };

        if response.error_for_status_ref().is_err() {
            return Err(anyhow!(
                "Failed to get scripts embeddings from hub with error code: {}",
                response.status()
            ));
        }

        let hub_scripts = response.json::<Vec<HubScript>>().await?;

        for script in &hub_scripts {
            let hm = script_metadata(script);
            let embedding = Embedding {
                id: script.ask_id.clone().to_string(),
                vector: script.embedding.clone(),
                metadata: Some(hm),
            };
            self.db.insert_into_collection("scripts", embedding)?;
        }
        self.scripts_hub = Some(hub_base_url.clone());

        let response = match hub_base_url.as_str() {
            DEFAULT_HUB_BASE_URL => {
                let response = HTTP_CLIENT
                    .get("https://bucket.windmillhub.com/embeddings/resource_types_embeddings.json")
                    .send()
                    .await;
                if response.is_err() || response.as_ref().unwrap().error_for_status_ref().is_err() {
                    tracing::warn!(
                        "Failed to get resource types embeddings from bucket, trying hub..."
                    );
                    http_get_from_hub(
                        &HTTP_CLIENT,
                        &format!("{}/resource_types/embeddings", hub_base_url),
                        false,
                        None,
                        Some(pg_db),
                    )
                    .await?
                } else {
                    response.unwrap()
                }
            }
            _ => {
                http_get_from_hub(
                    &HTTP_CLIENT,
                    &format!("{}/resource_types/embeddings", hub_base_url),
                    false,
                    None,
                    Some(pg_db),
                )
                .await?
            }
        };

        if response.error_for_status_ref().is_err() {
            return Err(anyhow!(
                "Failed to get resource types embeddings from hub with error code: {}",
                response.status()
            ));
        }
        let hub_resource_types = response.json::<Vec<HubResourceType>>().await?;
        self.hub_resource_type_embeddings = Arc::new(
            hub_resource_types
                .into_iter()
                .map(|rt| (rt.name, rt.embedding))
                .collect(),
        );

        let index = resource_type_index(
            pg_db,
            embedder,
            &self.hub_resource_type_embeddings,
            &self.custom_resource_type_vectors,
        )
        .await?;
        self.replace_resource_types(index)
    }

    fn replace_resource_types(&mut self, index: ResourceTypeIndex) -> Result<()> {
        // Built aside and swapped in whole: an insert the collection refuses must not leave
        // searches on a half-filled index.
        const NEXT: &str = "resource_types_next";
        self.db.collections.remove(NEXT);
        self.db
            .create_collection(NEXT.to_string(), 384, Distance::Cosine)?;
        for embedding in index.embeddings {
            self.db.insert_into_collection(NEXT, embedding)?;
        }
        if let Some(next) = self.db.collections.remove(NEXT) {
            self.db
                .collections
                .insert("resource_types".to_string(), next);
        }
        self.resource_types_fingerprint = index.fingerprint;
        self.custom_resource_type_vectors = index.custom_vectors;
        Ok(())
    }

    fn rank_hub_scripts(
        &self,
        query_embedding: &[f32],
        limit: Option<i64>,
        filter: &ScriptFilter,
    ) -> Result<Vec<HubScriptResult>> {
        let collection = self
            .db
            .get_collection("scripts")
            .ok_or(Error::msg("no collection found"))?;
        rank_hub_scripts(collection, query_embedding, limit, filter)
    }

    fn match_hub_scripts_by_text(
        &self,
        text: &str,
        limit: Option<i64>,
        filter: &ScriptFilter,
    ) -> Vec<HubScriptResult> {
        let scripts: Vec<ListedHubScript> = self
            .db
            .get_collection("scripts")
            .map(|collection| {
                collection
                    .embeddings
                    .iter()
                    .filter_map(|e| listed_hub_script(e.metadata.as_ref()?))
                    .collect()
            })
            .unwrap_or_default();
        match_hub_scripts_by_text(&scripts, text, limit, filter)
    }

    fn rank_resource_types(
        &self,
        workspace: &str,
        query_embedding: &[f32],
        limit: Option<i64>,
    ) -> Result<Vec<ResourceTypeResult>> {
        let Some(collection) = self.db.get_collection("resource_types") else {
            return Ok(vec![]);
        };

        let filter = |embedding: &Embedding| {
            if let Some(metadata) = embedding.metadata.as_ref() {
                match metadata.get("workspace").map(|x| x.as_str()) {
                    Some("admins") => true,
                    Some(rt_workspace) => workspace == rt_workspace,
                    _ => false,
                }
            } else {
                false
            }
        };

        let results = collection.get_similarity(
            query_embedding,
            limit.unwrap_or(10) as usize,
            Some(&filter),
            Some(0.75),
        );

        let results: Result<Vec<ResourceTypeResult>> = results
            .iter()
            .map(|r| {
                let metadata = r
                    .embedding
                    .metadata
                    .as_ref()
                    .ok_or(Error::msg("no metadata"))?;
                Ok(ResourceTypeResult {
                    name: metadata
                        .get("name")
                        .ok_or(Error::msg("no name"))?
                        .to_owned(),
                    schema: match metadata.get("schema") {
                        Some(schema) => serde_json::from_str(schema)?,
                        None => None,
                    },
                    score: r.score,
                })
            })
            .collect();

        let results = trim_to_top_score(results?, 0.05, |r| r.score);

        Ok(results)
    }
}

/// Covers everything an indexed resource type is built from, whichever path wrote it: the
/// create and update routes, a hub sync's direct upserts, a delete.
///
/// A sum of per-row hashes needs no sort. Don't go back to an ORDER BY aggregate: sorting
/// every schema spills to disk once they exceed work_mem, on every check of every server.
#[cfg(feature = "embedding")]
async fn resource_types_fingerprint(pg_db: &Pool<Postgres>) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT count(*)::text || ':' || coalesce(sum(('x' || left(md5(workspace_id || '/' || name || '/' || coalesce(description, '') || '/' || coalesce(schema::text, '') || '/' || deprecated::text), 15))::bit(60)::bigint), 0)::text FROM resource_type",
    )
    .fetch_one(pg_db)
    .await?)
}

/// The fingerprint is read before the rows: a write landing in between leaves it stale, so
/// the next check indexes again rather than keeping an index that misses the write.
#[cfg(feature = "embedding")]
async fn resource_type_index(
    pg_db: &Pool<Postgres>,
    embedder: &Embedder,
    hub_embeddings: &HashMap<String, Vec<f32>>,
    known_custom_vectors: &HashMap<String, Vec<f32>>,
) -> Result<ResourceTypeIndex> {
    let fingerprint = resource_types_fingerprint(pg_db).await?;
    // A deprecated type still works, but suggesting it would steer generated code to it
    // rather than to the replacement its description names.
    let resource_types: Vec<ResourceType> =
        sqlx::query_as!(ResourceType, "SELECT workspace_id, name, schema, description, created_by, edited_at, format_extension, is_fileset, display_name, deprecated from resource_type WHERE NOT deprecated ORDER BY name",)
            .fetch_all(pg_db)
            .await?;

    let custom_text = |rt: &ResourceType| {
        format!(
            "{};{}",
            rt.name,
            rt.description.as_deref().unwrap_or_default()
        )
    };
    // Embedded together, so the hub gets a few batched requests rather than one per type.
    let mut to_embed: Vec<String> = resource_types
        .iter()
        .filter(|rt| !hub_embeddings.contains_key(&rt.name))
        .map(custom_text)
        .filter(|text| !known_custom_vectors.contains_key(text))
        .collect();
    to_embed.sort();
    to_embed.dedup();
    let new_vectors: HashMap<String, Vec<f32>> = to_embed
        .iter()
        .cloned()
        .zip(embedder.embed_all(&to_embed).await?)
        .collect();

    let mut embeddings = Vec::with_capacity(resource_types.len());
    let mut custom_vectors = HashMap::new();
    for rt in resource_types {
        let mut hm = HashMap::new();
        hm.insert("name".to_string(), rt.name.clone());
        if let Some(schema) = rt.schema.clone() {
            hm.insert("schema".to_string(), serde_json::to_string(&schema)?);
        }
        hm.insert("workspace".to_string(), rt.workspace_id.clone());

        let vector = match hub_embeddings.get(&rt.name) {
            Some(vector) => vector.clone(),
            None => {
                let text = custom_text(&rt);
                let vector = known_custom_vectors
                    .get(&text)
                    .or_else(|| new_vectors.get(&text))
                    .ok_or_else(|| anyhow!("no vector for resource type {}", rt.name))?
                    .clone();
                custom_vectors.insert(text, vector.clone());
                vector
            }
        };

        embeddings.push(Embedding {
            // Neither part can hold a `/`, so two types never share an id; with `_` between
            // them, `acme_c` + `c_x` and `acme` + `c_c_x` would.
            id: format!("{}/{}", rt.workspace_id, rt.name),
            vector,
            metadata: Some(hm),
        });
    }
    Ok(ResourceTypeIndex { fingerprint, embeddings, custom_vectors: Arc::new(custom_vectors) })
}

/// The full fill runs once a day, so a resource type created or synced in between would stay
/// unsearchable until then; this re-indexes the resource types alone when the table changed.
#[cfg(feature = "embedding")]
pub async fn refresh_resource_type_embeddings(pg_db: &Pool<Postgres>) -> Result<()> {
    if EMBEDDINGS_DB.read().await.is_none() {
        return Ok(());
    }
    let fingerprint = resource_types_fingerprint(pg_db).await?;
    let (hub_embeddings, custom_vectors) = match EMBEDDINGS_DB.read().await.as_ref() {
        Some(db) if db.resource_types_fingerprint != fingerprint => (
            db.hub_resource_type_embeddings.clone(),
            db.custom_resource_type_vectors.clone(),
        ),
        _ => return Ok(()),
    };
    let Some(embedder) = EMBEDDER.read().await.clone() else {
        return Ok(());
    };
    let index = resource_type_index(pg_db, &embedder, &hub_embeddings, &custom_vectors).await?;
    if let Some(db) = EMBEDDINGS_DB.write().await.as_mut() {
        // A full fill that landed meanwhile indexed the types from newer hub vectors than
        // the ones this index was built from.
        if Arc::ptr_eq(&db.hub_resource_type_embeddings, &hub_embeddings) {
            db.replace_resource_types(index)?;
        }
    }
    Ok(())
}

#[cfg(feature = "embedding")]
fn normalize_l2(v: &Tensor) -> Result<Tensor> {
    Ok(v.broadcast_div(&v.sqr()?.sum_keepdim(1)?.sqrt()?)?)
}

#[cfg(feature = "embedding")]
pub fn load_embeddings_db(db: &Pool<Postgres>) -> () {
    let disable_embedding = std::env::var("DISABLE_EMBEDDING")
        .ok()
        .map(|x| x.parse::<bool>().unwrap_or(false))
        .unwrap_or(false);

    if !disable_embedding {
        let resource_types_db = db.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(
                    *RESOURCE_TYPE_EMBEDDINGS_CHECK_INTERVAL_SECS,
                ))
                .await;
                if let Err(e) = refresh_resource_type_embeddings(&resource_types_db).await {
                    tracing::warn!("Failed to refresh resource type embeddings: {e:#}");
                }
            }
        });

        let embedder_ready = Arc::new(tokio::sync::Notify::new());
        let model_ready = embedder_ready.clone();
        tokio::spawn(async move {
            // Keep retrying model init: a transient failure here must not
            // permanently disable embeddings until the next process restart.
            // Backoff decays to the pulling interval so an environment where it
            // can never succeed (e.g. air-gapped, embeddings left enabled)
            // settles into ~1 attempt/interval rather than a tight error loop.
            let mut backoff_secs = *HUB_EMBEDDINGS_RETRY_INTERVAL_SECS;
            loop {
                match ModelInstance::new().await {
                    Ok(model_instance) => {
                        *EMBEDDER.write().await = Some(Embedder::Local(Arc::new(model_instance)));
                        model_ready.notify_one();
                        break;
                    }
                    Err(e) => {
                        tracing::error!(
                            "Failed to initialize model instance: {}. Retrying in {}s...",
                            e,
                            backoff_secs
                        );
                        // The hub is asked again between model attempts, which back off to a
                        // day: a license key or private hub set after startup is picked up
                        // within minutes.
                        let mut waited = 0;
                        loop {
                            if EMBEDDER.read().await.is_none() && hub_embeds().await {
                                tracing::warn!(
                                    "The private hub embeds search queries until the model loads here"
                                );
                                *EMBEDDER.write().await = Some(Embedder::Hub);
                                model_ready.notify_one();
                            }
                            if waited >= backoff_secs {
                                break;
                            }
                            let step = (backoff_secs - waited).min(HUB_PROBE_INTERVAL_SECS);
                            tokio::time::sleep(std::time::Duration::from_secs(step)).await;
                            waited += step;
                        }
                        backoff_secs = backoff_secs
                            .saturating_mul(2)
                            .min(*HUB_EMBEDDINGS_PULLING_INTERVAL_SECS);
                    }
                }
            }
        });

        let db_clone = db.clone();
        tokio::spawn(async move {
            embedder_ready.notified().await;
            let mut backoff_secs = *HUB_EMBEDDINGS_RETRY_INTERVAL_SECS;
            loop {
                let sleep_secs = if update_embeddings_db(&db_clone).await {
                    backoff_secs = *HUB_EMBEDDINGS_RETRY_INTERVAL_SECS;
                    *HUB_EMBEDDINGS_PULLING_INTERVAL_SECS
                } else {
                    if let Err(e) = index_resource_types_alone(&db_clone).await {
                        tracing::warn!("Failed to index the resource types alone: {e:#}");
                    }
                    let secs = backoff_secs;
                    backoff_secs = backoff_secs
                        .saturating_mul(2)
                        .min(*HUB_EMBEDDINGS_PULLING_INTERVAL_SECS);
                    secs
                };
                tokio::time::sleep(std::time::Duration::from_secs(sleep_secs)).await;
            }
        });
    }
}

#[cfg(feature = "embedding")]
pub async fn update_embeddings_db(db: &Pool<Postgres>) -> bool {
    let embedder = EMBEDDER.read().await.clone();
    if let Some(embedder) = embedder {
        tracing::info!("Creating embeddings DB...");
        let new_embeddings_db = EmbeddingsDb::new(&db, &embedder).await;
        if let Err(e) = new_embeddings_db.as_ref() {
            tracing::error!("Failed to create embeddings db: {}", e);
            false
        } else {
            let mut embeddings_db = EMBEDDINGS_DB.write().await;
            *embeddings_db = new_embeddings_db.ok();
            tracing::info!("Created embeddings DB");
            true
        }
    } else {
        tracing::error!("Could not update embeddings DB, model instance not initialized");
        false
    }
}

/// After a failed full fill, so a fill still downloading at startup is not raced. A full fill
/// that succeeds later replaces this index.
#[cfg(feature = "embedding")]
async fn index_resource_types_alone(pg_db: &Pool<Postgres>) -> Result<()> {
    if EMBEDDINGS_DB.read().await.is_some() {
        return Ok(());
    }
    let Some(embedder) = EMBEDDER.read().await.clone() else {
        return Ok(());
    };
    let started = std::time::Instant::now();
    let embeddings_db = EmbeddingsDb::resource_types_only(pg_db, &embedder).await?;
    let mut current = EMBEDDINGS_DB.write().await;
    if current.is_none() {
        *current = Some(embeddings_db);
        tracing::info!(
            "Indexed the resource types alone in {:?}, without the hub's embeddings",
            started.elapsed()
        );
    }
    Ok(())
}

pub fn workspaced_service() -> Router {
    Router::new().route("/query_resource_types", get(query_resource_types))
}

pub fn global_service() -> Router {
    Router::new().route("/query_hub_scripts", get(query_hub_scripts))
}

#[cfg(all(test, feature = "embedding"))]
mod tests {
    use super::trim_to_top_score;

    // The blob carries an explicit `"description": null` for roughly a fifth of hub
    // scripts, and an older hub omits the key entirely. A bare String here fails the
    // whole 155 MB array and takes hub search down with it.
    #[test]
    fn reads_a_hub_script_whether_or_not_it_has_a_description() {
        let present = r#"{"ask_id":1,"id":2,"version_id":3,"summary":"s","description":"d","app":"a","kind":"script","embedding":[]}"#;
        let null = r#"{"ask_id":1,"id":2,"version_id":3,"summary":"s","description":null,"app":"a","kind":"script","embedding":[]}"#;
        let missing = r#"{"ask_id":1,"id":2,"version_id":3,"summary":"s","app":"a","kind":"script","embedding":[]}"#;

        assert_eq!(
            serde_json::from_str::<super::HubScript>(present)
                .unwrap()
                .description,
            Some("d".to_string())
        );
        for without in [null, missing] {
            assert_eq!(
                serde_json::from_str::<super::HubScript>(without)
                    .unwrap()
                    .description,
                None
            );
        }
    }

    // A role allowed Slack at Read: a Slack script that can write outscores the read-only one by
    // more than the 5% cut, so filtering after the search would leave the role nothing.
    #[test]
    fn a_role_filter_applies_before_the_score_cut() {
        use super::{rank_hub_scripts, script_metadata, HubScript, ScriptFilter};
        use tinyvector::{db::Collection, db::Embedding, similarity::Distance};

        let script = |id: i64, read_only: &str, vector: Vec<f32>| {
            let json = format!(
                r#"{{"ask_id":{id},"id":{id},"version_id":{id},"summary":"s{id}","app":"Slack","kind":"script","embedding":[]{read_only}}}"#
            );
            let hub_script: HubScript = serde_json::from_str(&json).unwrap();
            Embedding { id: id.to_string(), vector, metadata: Some(script_metadata(&hub_script)) }
        };
        let collection = Collection {
            dimension: 2,
            distance: Distance::Cosine,
            embeddings: vec![
                script(1, "", vec![1.0, 0.0]),
                script(2, r#","read_only":true"#, vec![0.9, 0.435_89]),
            ],
        };
        let ids = |filter: &ScriptFilter| -> Vec<(i64, bool)> {
            rank_hub_scripts(&collection, &[1.0, 0.0], Some(20), filter)
                .unwrap()
                .iter()
                .map(|r| (r.ask_id, r.read_only))
                .collect()
        };

        assert_eq!(ids(&ScriptFilter::default()), vec![(1, false)]);
        use windmill_common::roles::{HubAccess, HubAllowance};
        let at_read = |key: &str| ScriptFilter {
            allowed: Some(HubAllowance::List(
                [(key.to_string(), HubAccess::Read)].into(),
            )),
            ..Default::default()
        };
        assert_eq!(ids(&at_read("slack")), vec![(2, true)]);
        assert_eq!(ids(&at_read("*")), vec![(2, true)]);
    }

    #[test]
    fn trims_scores_more_than_5pct_below_top() {
        // top=1.0, cutoff at 0.95: 0.96 stays (0.04 drop), 0.93 is the first
        // beyond the cutoff so take_while stops there and drops the tail.
        let kept = trim_to_top_score(vec![1.0f32, 0.97, 0.96, 0.93, 0.9], 0.05, |s| *s);
        assert_eq!(kept, vec![1.0, 0.97, 0.96]);
    }

    #[test]
    fn keeps_all_when_tightly_clustered() {
        let kept = trim_to_top_score(vec![0.9f32, 0.89, 0.88], 0.05, |s| *s);
        assert_eq!(kept, vec![0.9, 0.89, 0.88]);
    }

    #[test]
    fn passes_through_zero_or_one_result() {
        assert_eq!(
            trim_to_top_score(Vec::<f32>::new(), 0.05, |s| *s),
            Vec::<f32>::new()
        );
        assert_eq!(trim_to_top_score(vec![0.42f32], 0.05, |s| *s), vec![0.42]);
    }
}

#[cfg(test)]
mod text_match_tests {
    use super::{match_hub_scripts_by_text, text_match_score, ListedHubScript, ScriptFilter};

    #[test]
    fn matches_hub_scripts_by_text_within_the_filter() {
        let script =
            |id: i64, app: &str, summary: &str, description: Option<&str>| ListedHubScript {
                ask_id: id,
                id,
                version_id: id,
                summary: summary.to_string(),
                description: description.map(str::to_string),
                app: app.to_string(),
                kind: "script".to_string(),
                read_only: id == 3,
            };
        let scripts = [
            script(1, "acme", "Create invoice", None),
            script(2, "acme", "Close order", Some("Sends the final invoice")),
            script(3, "Billing", "Get invoice", None),
            script(4, "slack", "Send message", None),
        ];
        let ids = |text: &str, filter: ScriptFilter| -> Vec<i64> {
            match_hub_scripts_by_text(&scripts, text, None, &filter)
                .iter()
                .map(|r| r.ask_id)
                .collect()
        };

        assert_eq!(ids("invoice", ScriptFilter::default()), vec![1, 3, 2]);
        // 3 shares one word of the three.
        assert_eq!(
            ids("acme create invoice", ScriptFilter::default()),
            vec![1, 2]
        );
        assert_eq!(
            ids(
                "close zendesk support ticket quickly",
                ScriptFilter::default()
            ),
            Vec::<i64>::new()
        );
        let acme = ScriptFilter { app: Some("acme".to_string()), ..Default::default() };
        assert_eq!(ids("invoice", acme), vec![1, 2]);
        use windmill_common::roles::{HubAccess, HubAllowance};
        let read = ScriptFilter {
            allowed: Some(HubAllowance::List(
                [("*".to_string(), HubAccess::Read)].into(),
            )),
            ..Default::default()
        };
        assert_eq!(ids("invoice", read), vec![3]);
    }

    // A query names the service, which a type's name only contains ("postgres" in
    // `postgresql`): an exact comparison finds nothing for "postgres database".
    #[test]
    fn ranks_a_name_match_above_a_description_match() {
        let words = vec!["postgres".to_string(), "database".to_string()];
        assert_eq!(
            text_match_score(&words, "PostgreSQL", "PostgreSQL connection"),
            1.5
        );
        assert_eq!(
            text_match_score(&words, "mysql", "MySQL database credentials"),
            1.0
        );
        assert_eq!(text_match_score(&words, "slack", "Slack bot token"), 0.0);
    }

    // Each of these ranked another app's script first: "a" matched as a name part, "tweets"
    // missed "Tweet", "post" inside `postgresql` scored like a word, and naming the app counted
    // for no more than a shared verb.
    #[test]
    fn ranks_the_named_app_and_whole_words_first() {
        let script = |id: i64, app: &str, summary: &str| ListedHubScript {
            ask_id: id,
            id,
            version_id: id,
            summary: summary.to_string(),
            description: None,
            app: app.to_string(),
            kind: "script".to_string(),
            read_only: false,
        };
        let scripts = [
            script(1, "linode", "Open a support ticket"),
            script(2, "postgresql", "Execute arbitrary Query"),
            script(3, "zendesk", "Create Ticket"),
            script(4, "twitter", "Post a Tweet"),
            script(5, "postgresql", "Create table"),
            script(6, "linkedin", "Create Post"),
        ];
        let first = |text: &str| {
            match_hub_scripts_by_text(&scripts, text, None, &ScriptFilter::default())
                .first()
                .map(|r| r.ask_id)
        };
        assert_eq!(first("open a zendesk ticket"), Some(3));
        assert_eq!(first("post tweets"), Some(4));
        assert_eq!(first("query postgres"), Some(2));
        assert_eq!(first("create post"), Some(6));
    }

    // Many services go by a short name; matching it inside other names would rank `ms365`
    // with `s3`.
    #[test]
    fn matches_a_short_word_only_as_a_whole_name_part() {
        let words = vec!["s3".to_string()];
        assert_eq!(text_match_score(&words, "s3", "Amazon S3 bucket"), 2.0);
        assert_eq!(text_match_score(&words, "aws_s3", ""), 2.0);
        assert_eq!(text_match_score(&words, "ms365", "mentions s3"), 0.0);
    }
}
