/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2026
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! Whether whoever performs each read holds the access it takes, read in that principal's own
//! RLS session with the query `/access/get` lists their items with.

use std::collections::BTreeMap;

use windmill_api_auth::ApiAuthed;
use windmill_api_scripts::body_parse::item_reference::ItemKind;
use windmill_common::{db::UserDB, error::Result, DB};

use super::{Access, Reader, Reference, RunsAs};
use crate::access::{check_principal, fetch_target, held_items};

const KINDS: [&str; 4] = ["script", "flow", "resource", "variable"];

fn kind_name(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Script => "script",
        ItemKind::Flow => "flow",
        ItemKind::Resource => "resource",
        ItemKind::Variable => "variable",
    }
}

/// Who performs a read: an account by its principal, and `run_by` for whoever runs the item as
/// themselves or opens the app. `None` when nobody is named.
fn performer(reader: &Reader, runs_as: &RunsAs, run_by: Option<&str>) -> Option<String> {
    match (reader, runs_as) {
        (Reader::Account { principal }, _)
        | (Reader::Root, RunsAs::Account { principal: Some(principal) }) => Some(principal.clone()),
        (Reader::Root, RunsAs::Account { principal: None }) => None,
        (Reader::Root, RunsAs::Caller) | (Reader::Viewer, _) => run_by.map(str::to_string),
    }
}

/// Sets `performer` and `held` on each reference. A principal whose access the caller may not
/// view, or that cannot run anything, is named in `errors` and its reads keep no `held`.
pub(super) async fn check(
    authed: &ApiAuthed,
    db: &DB,
    user_db: &UserDB,
    w_id: &str,
    runs_as: &RunsAs,
    run_by: Option<&str>,
    references: &mut [Reference],
    errors: &mut Vec<String>,
) -> Result<()> {
    let mut by_performer: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, reference) in references.iter_mut().enumerate() {
        reference.performer = performer(&reference.reader, runs_as, run_by);
        if let Some(principal) = &reference.performer {
            by_performer.entry(principal.clone()).or_default().push(i);
        }
    }
    for (principal, indices) in by_performer {
        let target = match check_principal(authed, &principal) {
            Ok((prefix, name)) => fetch_target(db, w_id, prefix, name, &principal).await,
            Err(e) => Err(e),
        };
        let target = match target {
            Ok(target) => target,
            Err(e) => {
                errors.push(format!("{principal}: what they hold was not checked: {e}"));
                continue;
            }
        };
        let paths: Vec<String> = indices
            .iter()
            .map(|&i| references[i].path.clone())
            .collect();
        let items = held_items(user_db.clone(), &target, w_id, &KINDS, &paths).await?;
        for i in indices {
            let reference = &mut references[i];
            let write = items.get(&(
                kind_name(reference.kind).to_string(),
                reference.path.clone(),
            ));
            // Admin sessions read every row; what they may write is not in the row's grants.
            reference.held = Some(write.is_some_and(|write| {
                target.is_admin || *write || reference.access != Access::Write
            }));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_read_is_checked_against_whoever_performs_it() {
        let account = Reader::Account { principal: "u/bot".to_string() };
        let publisher = RunsAs::Account { principal: Some("u/owner".to_string()) };
        let unnamed = RunsAs::Account { principal: None };
        let run_by = Some("u/alice");
        let cases = [
            (&account, &RunsAs::Caller, Some("u/bot")),
            (&Reader::Root, &publisher, Some("u/owner")),
            (&Reader::Root, &RunsAs::Caller, Some("u/alice")),
            (&Reader::Root, &unnamed, None),
            // An app's viewer is whoever opens it, whatever its runnables run as.
            (&Reader::Viewer, &publisher, Some("u/alice")),
        ];
        for (reader, runs_as, expected) in cases {
            assert_eq!(
                performer(reader, runs_as, run_by).as_deref(),
                expected,
                "{reader:?} under {runs_as:?}"
            );
        }
        assert_eq!(performer(&Reader::Viewer, &publisher, None), None);
    }
}
