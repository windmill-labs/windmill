/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2026
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! What an item reads when it runs, who performs each read and, on request, whether they hold
//! the access it takes (`docs/access-reads.md`).
//!
//! [`scan`] reads one item's content, [`graph`] fetches what it reaches, [`tag`] credits each read
//! to the identity the runtime performs it as, and [`held`] checks that identity's grants.

mod graph;
mod held;
mod scan;
mod tag;

use std::sync::Arc;

use axum::{
    extract::{Extension, Path},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{value::RawValue, Value};
use windmill_api_auth::ApiAuthed;
use windmill_api_scripts::body_parse::{asset_parser::AssetKind, item_reference::ItemKind};
use windmill_common::{
    db::UserDB,
    error::{Error, JsonResult, Result},
    DB,
};

use graph::{fetch_graph, fetch_root, join_error};
use scan::{
    app_node, app_runs_as, flow_node, item_runs_as, script_lang, script_node, Node, NodeKey,
};

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum RootKind {
    Script,
    Flow,
    App,
}

impl RootKind {
    fn as_str(self) -> &'static str {
        match self {
            RootKind::Script => "script",
            RootKind::Flow => "flow",
            RootKind::App => "app",
        }
    }
}

#[derive(Deserialize)]
pub struct ReadsRequest {
    kind: RootKind,
    /// The saved item to scan or, with `source`, the path that labels it.
    path: Option<String>,
    /// Unsaved editor content, scanned in place of the saved item.
    source: Option<ReadsSource>,
    /// Also check whether whoever performs each read holds the access it takes.
    check: Option<ReadsCheck>,
}

#[derive(Deserialize)]
pub struct ReadsSource {
    language: Option<String>,
    content: Option<String>,
    modules: Option<Value>,
    value: Option<Box<RawValue>>,
    schema: Option<Value>,
    on_behalf_of: Option<String>,
    policy: Option<Value>,
}

#[derive(Deserialize)]
pub struct ReadsCheck {
    /// `u/<user>` or `g/<group>`: who runs the item when it runs as its caller, and who opens
    /// the app.
    run_by: Option<String>,
}

/// Who performs a read.
#[derive(Serialize, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Reader {
    /// Whoever opens the app: a full-code app's frontend calls the API with their session.
    Viewer,
    /// Whoever the scanned item runs as, which `runs_as` names.
    Root,
    /// The fixed identity of a runnable the item reaches.
    Account { principal: String },
}

#[derive(Serialize, PartialEq, Debug)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum RunsAs {
    Caller,
    /// `principal` is missing for an app whose policy names no account.
    Account {
        #[serde(skip_serializing_if = "Option::is_none")]
        principal: Option<String>,
    },
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Read,
    Write,
    /// Started through the run API, which takes read on the item.
    Run,
}

#[derive(Serialize, PartialEq, Debug)]
pub struct Reference {
    kind: ItemKind,
    path: String,
    access: Access,
    reader: Reader,
    sources: Vec<String>,
    /// With `check`: the principal who performs the read, when one is named.
    #[serde(skip_serializing_if = "Option::is_none")]
    performer: Option<String>,
    /// With `check`: whether `performer` holds the access. Absent when it was not checked.
    #[serde(skip_serializing_if = "Option::is_none")]
    held: Option<bool>,
}

#[derive(Serialize, PartialEq, Debug)]
pub struct OtherAsset {
    kind: AssetKind,
    path: String,
    reader: Reader,
    sources: Vec<String>,
}

#[derive(Serialize, Debug)]
pub struct ReadsReport {
    runs_as: RunsAs,
    references: Vec<Reference>,
    others: Vec<OtherAsset>,
    errors: Vec<String>,
}

fn root_from_source(kind: RootKind, item: &str, source: ReadsSource) -> Result<(Node, RunsAs)> {
    let article = if matches!(kind, RootKind::App) {
        "an"
    } else {
        "a"
    };
    let missing = |field: &str| {
        Error::BadRequest(format!(
            "the source of {article} {} needs {field}",
            kind.as_str()
        ))
    };
    Ok(match kind {
        RootKind::Script => {
            let content = source.content.ok_or_else(|| missing("content"))?;
            let language = source.language.as_deref().and_then(script_lang);
            let node = script_node(
                item,
                language,
                &content,
                source.modules.as_ref(),
                source.schema.as_ref(),
            );
            (node, item_runs_as(source.on_behalf_of))
        }
        RootKind::Flow => {
            let value = source.value.ok_or_else(|| missing("value"))?;
            let node = flow_node(item, value.get(), source.schema.as_ref());
            (node, item_runs_as(source.on_behalf_of))
        }
        RootKind::App => {
            let value = source.value.ok_or_else(|| missing("value"))?;
            let value: Value = serde_json::from_str(value.get())
                .map_err(|e| Error::BadRequest(format!("the app's value is not JSON: {e}")))?;
            (app_node(item, &value), app_runs_as(source.policy.as_ref()))
        }
    })
}

pub async fn get_reads(
    authed: ApiAuthed,
    Extension(db): Extension<DB>,
    Extension(user_db): Extension<UserDB>,
    Path(w_id): Path<String>,
    Json(request): Json<ReadsRequest>,
) -> JsonResult<ReadsReport> {
    let ReadsRequest { kind, path, source, check } = request;
    let run_by = check.as_ref().and_then(|c| c.run_by.as_deref());
    if run_by.is_some_and(|p| {
        !p.split_once('/')
            .is_some_and(|(prefix, name)| matches!(prefix, "u" | "g") && !name.is_empty())
    }) {
        return Err(Error::BadRequest(
            "check.run_by must be u/<user> or g/<group>".to_string(),
        ));
    }
    let (root, runs_as) = match (source, path.as_deref()) {
        (Some(source), _) => {
            let item = path.clone().unwrap_or_else(|| kind.as_str().to_string());
            let (node, runs_as) =
                tokio::task::spawn_blocking(move || root_from_source(kind, &item, source))
                    .await
                    .map_err(join_error)??;
            (Arc::new(node), runs_as)
        }
        (None, Some(path)) => fetch_root(&authed, &user_db, &w_id, kind, path).await?,
        (None, None) => return Err(Error::BadRequest("path or source is required".to_string())),
    };
    let mut errors = vec![];
    // Said from `runs_as`, so a saved app and its unsaved source report it alike.
    if runs_as == (RunsAs::Account { principal: None }) {
        let item = path.as_deref().unwrap_or("the app");
        errors.push(format!(
            "{item} has no account to run its runnables as, so they fail until it is redeployed"
        ));
    }
    let root_path = path.and_then(|path| match kind {
        RootKind::Script => Some(NodeKey::Script { path, hash: None }),
        RootKind::Flow => Some(NodeKey::Flow(path)),
        RootKind::App => None,
    });
    let graph = fetch_graph(&authed, &user_db, &w_id, root, &runs_as, root_path).await?;
    let mut tagged = tag::tag(&graph);
    errors.append(&mut tagged.errors);
    if check.is_some() {
        held::check(
            &authed,
            &db,
            &user_db,
            &w_id,
            &runs_as,
            run_by,
            &mut tagged.references,
            &mut errors,
        )
        .await?;
    }
    Ok(Json(ReadsReport {
        runs_as,
        references: tagged.references,
        others: tagged.others,
        errors,
    }))
}
