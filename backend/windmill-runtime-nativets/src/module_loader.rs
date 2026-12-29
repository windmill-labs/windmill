/*
 * Author: Ruben Fiszel
 * Copyright: Windmill Labs, Inc 2022
 * This file and its contents are licensed under the AGPLv3 License.
 * Please see the included NOTICE for copyright information and
 * LICENSE-AGPL for a copy of the license.
 */

//! The module loader of the nativets isolates.

use std::collections::HashMap;

use deno_core::{
    resolve_import, v8, ImportAttributesContext, ModuleLoadOptions, ModuleLoadReferrer,
    ModuleLoadResponse, ModuleLoader, ModuleResolveResponse, ModuleSpecifier, ResolutionKind,
};
use deno_error::JsErrorBox;

/// The user script, registered from code by `load_user_module`.
pub(crate) const USER_MODULE: &str = "file:///eval.ts";
/// The Windmill client, registered from code by `load_client_module`.
pub(crate) const CLIENT_MODULE: &str = "file:///windmill.ts";

/// Resolves only the modules the runtime registers from code and loads none.
///
/// Both are put in the module map before anything imports them, so an import of
/// either is served from there; every other specifier, whatever its scheme, is
/// refused at resolution, and `load` refuses whatever still reaches it (e.g. a
/// built-in specifier requested under another module type).
pub(crate) struct BuiltinModuleLoader;

fn is_builtin(specifier: &ModuleSpecifier) -> bool {
    matches!(specifier.as_str(), USER_MODULE | CLIENT_MODULE)
}

fn not_available(specifier: &str) -> JsErrorBox {
    JsErrorBox::type_error(format!(
        "Cannot import \"{specifier}\": a native script can import only './windmill.ts'"
    ))
}

impl ModuleLoader for BuiltinModuleLoader {
    fn resolve(
        &self,
        specifier: &str,
        referrer: &str,
        _kind: ResolutionKind,
    ) -> ModuleResolveResponse {
        match resolve_import(specifier, referrer) {
            Ok(resolved) if is_builtin(&resolved) => Ok(resolved),
            _ => Err(not_available(specifier)),
        }
    }

    fn load(
        &self,
        module_specifier: &ModuleSpecifier,
        _maybe_referrer: Option<&ModuleLoadReferrer>,
        _options: ModuleLoadOptions,
    ) -> ModuleLoadResponse {
        ModuleLoadResponse::Sync(Err(not_available(module_specifier.as_str())))
    }
}

/// No import needs attributes: the built-in modules are plain JavaScript.
pub(crate) fn refuse_import_attributes(
    scope: &mut v8::PinScope,
    attributes: &HashMap<String, String>,
    context: &ImportAttributesContext,
) {
    if attributes.is_empty() {
        return;
    }
    let msg = format!(
        "Import attributes are not supported in native scripts (importing \"{}\"){}",
        context.specifier,
        context.format_location()
    );
    let message = v8::String::new(scope, &msg).unwrap_or_else(|| v8::String::empty(scope));
    let exception = v8::Exception::type_error(scope, message);
    scope.throw_exception(exception);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_only_builtin_modules() {
        let loader = BuiltinModuleLoader;
        for (specifier, referrer) in [
            ("./windmill.ts", USER_MODULE),
            ("/windmill.ts", USER_MODULE),
            (CLIENT_MODULE, USER_MODULE),
            (USER_MODULE, "<anon>"),
        ] {
            assert!(
                loader
                    .resolve(specifier, referrer, ResolutionKind::Import)
                    .is_ok(),
                "{specifier} from {referrer}"
            );
        }
        for specifier in [
            "./other.ts",
            "/etc/hostname",
            "file:///etc/hostname",
            "../../etc/hostname",
            "data:text/javascript,export default 1",
            "blob:null/0b4d2e1c",
            "https://example.com/mod.ts",
            "node:fs",
            "npm:lodash",
            "jsr:@std/path",
            "ext:core/mod.js",
            "lodash",
        ] {
            for kind in [ResolutionKind::Import, ResolutionKind::DynamicImport] {
                assert!(
                    loader.resolve(specifier, USER_MODULE, kind).is_err(),
                    "{specifier} should not resolve"
                );
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn script_imports_only_builtin_modules() {
        let dir = std::env::temp_dir().join(format!("wm_nativets_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let module = dir.join("mod.js");
        std::fs::write(&module, "export default 'from disk';").unwrap();
        let url = ModuleSpecifier::from_file_path(&module)
            .unwrap()
            .to_string();

        let ts = r#"
import * as wmill from "./windmill.ts";
export async function main(url: string) {
    const out = [typeof wmill.getVariable];
    for (const attempt of [
        () => import(url),
        () => import(url, { with: { type: "text" } }),
        () => import("./windmill.ts", { with: { type: "text" } }),
        () => import("data:text/javascript,export default 1"),
    ]) {
        try {
            out.push((await attempt()).default);
        } catch (e) {
            out.push(e instanceof TypeError ? "refused" : String(e));
        }
    }
    return out;
}
"#;
        let js = crate::transpile_ts(ts.to_string()).unwrap();
        crate::setup_deno_runtime(windmill_nativets_snapshot::SNAPSHOT).expect("V8 init failed");
        let mut iso = crate::PrewarmedIsolate::spawn(
            String::new(),
            js,
            crate::NativeAnnotation::default(),
            vec!["url".to_string()],
            None,
        );
        iso.wait_ready().await.unwrap();
        let r = iso
            .start_execution(serde_json::json!({ "url": url }).to_string())
            .wait()
            .await
            .unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let out: serde_json::Value = serde_json::from_str(r.result.unwrap().get()).unwrap();
        assert_eq!(
            out,
            serde_json::json!(["function", "refused", "refused", "refused", "refused"])
        );
    }
}
