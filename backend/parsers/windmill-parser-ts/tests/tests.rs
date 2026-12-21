#[cfg(test)]
mod tests {
    use serde_json::json;
    use windmill_parser::{Arg, MainArgSignature, ObjectProperty, ObjectType, Typ};
    use windmill_parser_ts::{
        parse_deno_signature, parse_expr_for_imports, parse_relative_imports,
        parse_runtime_relative_imports, remove_pinned_import_specifiers,
    };

    /// The server parses defaults natively, where a non-JSON literal cannot be evaluated
    /// but must still type and default the argument as the editor's wasm parse does.
    #[test]
    fn non_json_literal_defaults_parse_natively() {
        let code =
            "export function main(opts = { enabled: true, 'n': -1 }, tags = ['a'], o = { a: x }) {}";
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        let defaults: Vec<_> = sig
            .args
            .iter()
            .map(|a| (a.typ.clone(), a.default.clone()))
            .collect();
        assert_eq!(
            defaults,
            vec![
                (
                    Typ::Object(ObjectType::new(
                        None,
                        Some(vec![
                            ObjectProperty::new("enabled".into(), Box::new(Typ::Bool)),
                            ObjectProperty::new("n".into(), Box::new(Typ::Int)),
                        ])
                    )),
                    Some(json!({"enabled": true, "n": -1}))
                ),
                (Typ::List(Box::new(Typ::Str(None))), Some(json!(["a"]))),
                // Not a plain literal: typed by its shape, with no default value.
                (Typ::Object(ObjectType::new(None, None)), None),
            ]
        );
    }

    #[test]
    fn test_imports_basic() {
        let code = r#"
        import { foo } from "bar";
        import type { foo } from "bar2";
        import { type foo, bar } from "bar3";
                import { bar, type foo } from "bar7";

        import { type foo, type bar } from "bar4";
        import * as foo from "bar5";
        import foo from "bar6";
        export * from "bar8";
        export { foo } from "bar9";
        export { type foo } from "bar10";
        export { foo, type bar } from "bar11";
        export { type foo, type bar } from "bar12";
        export { type foo, bar } from "bar13";
        export { bar, type foo } from "bar14";
        export type { foo } from "bar15";
        "#;
        let imports = parse_expr_for_imports(code, true).unwrap();
        assert_eq!(
            imports,
            ["bar", "bar11", "bar13", "bar14", "bar3", "bar5", "bar6", "bar7", "bar8", "bar9"]
        );
    }

    #[test]
    fn test_remove_pinned_import_specifiers_rewrites_only_specifiers() {
        let code = r#"// héllo
import a from "pkg@1.2.3";
import b from "@scope/pkg@^2/sub";
export * from "other@3";
import rel from "./helper";
const c = await import("dyn@4");
const require = (v: string) => v;
const d = require("req@5");
// pkg@1.2.3
export const label = "pkg@1.2.3";
"#;
        assert_eq!(
            remove_pinned_import_specifiers(code).unwrap(),
            r#"// héllo
import a from "pkg";
import b from "@scope/pkg/sub";
export * from "other";
import rel from "./helper";
const c = await import("dyn");
const require = (v: string) => v;
const d = require("req@5");
// pkg@1.2.3
export const label = "pkg@1.2.3";
"#
        );
        assert_eq!(
            remove_pinned_import_specifiers("\u{feff}import a from 'pkg@1';").unwrap(),
            "\u{feff}import a from 'pkg';"
        );
        assert_eq!(
            remove_pinned_import_specifiers(
                "// a\r\n// b\r\nimport a from \"pkg@1\";\r\nimport b from 'x@2';"
            )
            .unwrap(),
            "// a\r\n// b\r\nimport a from \"pkg\";\r\nimport b from 'x';"
        );
    }

    #[test]
    fn test_parse_empty_main_signature() {
        let code = r#"
        export async function main() {
            return "Hello World";
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_basic_types() {
        let code = r#"
        export async function main(
            str_param: string,
            num_param: number,
            bool_param: boolean,
            any_param: any
        ) {
            return { str_param, num_param, bool_param, any_param };
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![
                    Arg {
                        name: "str_param".to_string(),
                        otyp: None,
                        typ: Typ::Str(None),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        name: "num_param".to_string(),
                        otyp: None,
                        typ: Typ::Float,
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        name: "bool_param".to_string(),
                        otyp: None,
                        typ: Typ::Bool,
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        name: "any_param".to_string(),
                        otyp: None,
                        typ: Typ::Unknown,
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                ],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_with_defaults() {
        let code = r#"
        export async function main(
            name: string = "World",
            count: number = 42,
            enabled: boolean = true
        ) {
            return { name, count, enabled };
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![
                    Arg {
                        name: "name".to_string(),
                        otyp: None,
                        typ: Typ::Str(None),
                        default: Some(json!("World")),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        name: "count".to_string(),
                        otyp: None,
                        typ: Typ::Float,
                        default: Some(json!(42)),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        name: "enabled".to_string(),
                        otyp: None,
                        typ: Typ::Bool,
                        default: Some(json!(true)),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                ],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_array_types() {
        let code = r#"
        export async function main(
            strings: string[],
            numbers: number[],
            items: any[]
        ) {
            return { strings, numbers, items };
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![
                    Arg {
                        name: "strings".to_string(),
                        otyp: None,
                        typ: Typ::List(Box::new(Typ::Str(None))),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        name: "numbers".to_string(),
                        otyp: None,
                        typ: Typ::List(Box::new(Typ::Float)),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        name: "items".to_string(),
                        otyp: None,
                        typ: Typ::List(Box::new(Typ::Unknown)),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                ],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_resource_types() {
        let code = r#"
        type Postgresql = Resource;

        export async function main(
            database: Postgresql
        ) {
            return { database };
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![Arg {
                    name: "database".to_string(),
                    otyp: None,
                    typ: Typ::Resource("postgresql".to_string()),
                    default: None,
                    has_default: false,
                    oidx: None,
                    otyp_inferred: false,
                },],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    // `json_schema.rs` gives this name the AI provider picker's format.
    #[test]
    fn test_parse_ai_provider() {
        let code = "import * as wmill from 'windmill-client'\nexport async function main(llm: wmill.AiProvider) {}";
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(sig.args[0].typ, Typ::Resource("ai_provider".to_string()));
    }

    #[test]
    fn test_parse_array_resource_types() {
        let code = r#"
        type Postgresql = Foo;

        export async function main(
            database: Postgresql[]
        ) {
            return { database };
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![Arg {
                    name: "database".to_string(),
                    otyp: None,
                    typ: Typ::List(Box::new(Typ::Resource("postgresql".to_string()))),
                    default: None,
                    has_default: false,
                    oidx: None,
                    otyp_inferred: false,
                },],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_interface_object() {
        let code = r#"
        interface UserConfig {
            name: string;
            age: number;
            active?: boolean;
        }
        
        export async function main(config: UserConfig) {
            return config;
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![Arg {
                    name: "config".to_string(),
                    otyp: None,
                    typ: Typ::Object(ObjectType::new(
                        Some("user_config".to_string()),
                        Some(vec![
                            ObjectProperty::new("name".to_string(), Box::new(Typ::Str(None))),
                            ObjectProperty::new("age".to_string(), Box::new(Typ::Float)),
                            ObjectProperty::new("active".to_string(), Box::new(Typ::Bool)),
                        ])
                    )),
                    default: None,
                    has_default: false,
                    oidx: None,
                    otyp_inferred: false,
                }],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_array_of_objects() {
        let code = r#"
        interface Item {
            id: string;
            value: number;
        }
        
        export async function main(items: Item[]) {
            return items;
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![Arg {
                    name: "items".to_string(),
                    otyp: None,
                    typ: Typ::List(Box::new(Typ::Object(ObjectType::new(
                        Some("item".to_string()),
                        Some(vec![
                            ObjectProperty::new("id".to_string(), Box::new(Typ::Str(None))),
                            ObjectProperty::new("value".to_string(), Box::new(Typ::Float)),
                        ])
                    )))),
                    default: None,
                    has_default: false,
                    oidx: None,
                    otyp_inferred: false,
                }],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_nested_objects() {
        let code = r#"
        interface Address {
            street: string;
            city: string;
        }
        
        interface Person {
            name: string;
            address: Address;
        }
        
        export async function main(person: Person) {
            return person;
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![Arg {
                    name: "person".to_string(),
                    otyp: None,
                    typ: Typ::Object(ObjectType::new(
                        Some("person".to_string()),
                        Some(vec![
                            ObjectProperty::new("name".to_string(), Box::new(Typ::Str(None))),
                            ObjectProperty::new(
                                "address".to_string(),
                                Box::new(Typ::Object(ObjectType::new(
                                    Some("address".to_string()),
                                    Some(vec![
                                        ObjectProperty::new(
                                            "street".to_string(),
                                            Box::new(Typ::Str(None))
                                        ),
                                        ObjectProperty::new(
                                            "city".to_string(),
                                            Box::new(Typ::Str(None))
                                        ),
                                    ])
                                )))
                            ),
                        ])
                    )),
                    default: None,
                    has_default: false,
                    oidx: None,
                    otyp_inferred: false,
                }],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_builtin_types() {
        let code = r#"
        export async function main(
            date_param: Date,
            base64_param: Base64,
            email_param: Email,
            sql_param: Sql
        ) {
            return { date_param, base64_param, email_param, sql_param };
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![
                    Arg {
                        name: "date_param".to_string(),
                        otyp: None,
                        typ: Typ::Datetime,
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        name: "base64_param".to_string(),
                        otyp: None,
                        typ: Typ::Bytes,
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        name: "email_param".to_string(),
                        otyp: None,
                        typ: Typ::Email,
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        name: "sql_param".to_string(),
                        otyp: None,
                        typ: Typ::Sql,
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                ],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_optional_parameters() {
        let code = r#"
        export async function main(
            required: string,
            optional?: number,
            with_default: boolean = false
        ) {
            return { required, optional, with_default };
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![
                    Arg {
                        name: "required".to_string(),
                        otyp: None,
                        typ: Typ::Str(None),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        name: "optional".to_string(),
                        otyp: None,
                        typ: Typ::Float,
                        default: None,
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        name: "with_default".to_string(),
                        otyp: None,
                        typ: Typ::Bool,
                        default: Some(json!(false)),
                        has_default: true,
                        oidx: None,
                        otyp_inferred: false,
                    },
                ],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_complex_interface() {
        let code = r#"
        interface Config {
            timeout: number;
            retries: number;
        }
        
        export async function main(
            config: Config,
            tags: string[]
        ) {
            return { config, tags };
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();

        assert_eq!(sig.args.len(), 2);
        assert_eq!(sig.args[0].name, "config");
        assert_eq!(sig.args[0].has_default, false);
        assert!(matches!(sig.args[0].typ, Typ::Object(_)));

        assert_eq!(sig.args[1].name, "tags");
        assert_eq!(sig.args[1].has_default, false);
        assert!(matches!(sig.args[1].typ, Typ::List(_)));
    }

    #[test]
    fn test_parse_no_main_function() {
        let code = r#"
        function helper() {
            return "helper";
        }
        
        const value = 42;
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![],
                auto_kind: Some("lib".to_string()),
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_custom_entrypoint() {
        let code = r#"
        export async function customMain(param: string) {
            return param;
        }
        "#;
        let sig = parse_deno_signature(code, false, false, Some("customMain".to_string())).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![Arg {
                    name: "param".to_string(),
                    otyp: None,
                    typ: Typ::Str(None),
                    default: None,
                    has_default: false,
                    oidx: None,
                    otyp_inferred: false,
                }],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_dyn_select() {
        let code = r#"
        export async function main(
            selector: DynSelect_my_options
        ) {
            return selector;
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![Arg {
                    name: "selector".to_string(),
                    otyp: None,
                    typ: Typ::DynSelect("my_options".to_string()),
                    default: None,
                    has_default: false,
                    oidx: None,
                    otyp_inferred: false,
                }],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_dyn_multiselect() {
        let code = r#"
        export async function main(
            selector: DynMultiselect_my_options
        ) {
            return selector;
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![Arg {
                    name: "selector".to_string(),
                    otyp: None,
                    typ: Typ::DynMultiselect("my_options".to_string()),
                    default: None,
                    has_default: false,
                    oidx: None,
                    otyp_inferred: false,
                }],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_union_array_type() {
        let code = r#"
        export async function main(
            items: string | string[],
            numbers: number[] | number,
            plain: string
        ) {
            return { items, numbers, plain };
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![
                    Arg {
                        name: "items".to_string(),
                        otyp: Some("string | string[]".to_string()),
                        typ: Typ::Unknown,
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        name: "numbers".to_string(),
                        otyp: Some("number[] | number".to_string()),
                        typ: Typ::Unknown,
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                    Arg {
                        name: "plain".to_string(),
                        otyp: None,
                        typ: Typ::Str(None),
                        default: None,
                        has_default: false,
                        oidx: None,
                        otyp_inferred: false,
                    },
                ],
                auto_kind: None,
                has_preprocessor: Some(false),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_invalid_typescript() {
        let code = r#"
        this is not valid typescript code {
        "#;
        let result = parse_deno_signature(code, false, false, None);
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_with_preprocessor() {
        let code = r#"
        export async function preprocessor() {
            return "preprocessed";
        }
        
        export async function main(param: string) {
            return param;
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![Arg {
                    name: "param".to_string(),
                    otyp: None,
                    typ: Typ::Str(None),
                    default: None,
                    has_default: false,
                    oidx: None,
                    otyp_inferred: false,
                }],
                auto_kind: None,
                has_preprocessor: Some(true),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_with_preprocessor_reexport() {
        // Test case for issue #6894: preprocessor re-export should be detected
        let code = r#"
        export { preprocessor } from "./extract_user_info_from_jwt_token";
        
        export async function main(param: string) {
            return param;
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(
            sig,
            MainArgSignature {
                star_args: false,
                star_kwargs: false,
                args: vec![Arg {
                    name: "param".to_string(),
                    otyp: None,
                    typ: Typ::Str(None),
                    default: None,
                    has_default: false,
                    oidx: None,
                    otyp_inferred: false,
                }],
                auto_kind: None,
                has_preprocessor: Some(true),
                ..Default::default()
            }
        );
    }

    #[test]
    fn test_parse_with_preprocessor_reexport_renamed() {
        // Test case for renamed re-exports
        let code = r#"
        export { preprocessor as preprocessor } from "./other";
        
        export async function main(param: string) {
            return param;
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(sig.has_preprocessor, Some(true));
    }

    #[test]
    fn test_parse_with_preprocessor_among_other_exports() {
        // Test case where preprocessor is one of many exports
        let code = r#"
        export { foo, preprocessor, bar } from "./utils";
        
        export async function main(param: string) {
            return param;
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(sig.has_preprocessor, Some(true));
    }

    #[test]
    fn test_parse_without_preprocessor_other_exports() {
        // Test case where there are exports but no preprocessor
        let code = r#"
        export { foo, bar } from "./utils";

        export async function main(param: string) {
            return param;
        }
        "#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        assert_eq!(sig.has_preprocessor, Some(false));
    }

    // ==========================================================================
    // Tests for parse_relative_imports
    // ==========================================================================

    #[test]
    fn test_relative_imports_dot() {
        let code = r#"
        import { helper } from "./helper";
        export async function main() { return helper(); }
        "#;
        let result = parse_relative_imports(code, "f/folder/script").unwrap();
        assert_eq!(result, vec!["f/folder/helper"]);
    }

    #[test]
    fn test_runtime_relative_imports_skip_type_only() {
        let code = r#"
        import type { Shape } from "./types";
        import { helper } from "./helper";
        export async function main(s: Shape) { return helper(s); }
        "#;
        let result = parse_runtime_relative_imports(code, "f/folder/script").unwrap();
        assert_eq!(result, vec!["f/folder/helper"]);
        let all = parse_relative_imports(code, "f/folder/script").unwrap();
        assert_eq!(all, vec!["f/folder/helper", "f/folder/types"]);
    }

    #[test]
    fn test_relative_imports_double_dot() {
        let code = r#"
        import { utils } from "../utils/helper";
        export async function main() { return utils(); }
        "#;
        let result = parse_relative_imports(code, "f/folder/subfolder/script").unwrap();
        assert_eq!(result, vec!["f/folder/utils/helper"]);
    }

    #[test]
    fn test_relative_imports_absolute_path() {
        let code = r#"
        import { shared } from "/f/shared/utils";
        export async function main() { return shared(); }
        "#;
        let result = parse_relative_imports(code, "f/folder/script").unwrap();
        assert_eq!(result, vec!["f/shared/utils"]);
    }

    #[test]
    fn test_relative_imports_mixed() {
        let code = r#"
        import { helper } from "./helper";
        import { utils } from "../utils";
        import { shared } from "/f/shared/lib";
        import lodash from "lodash";
        export async function main() { return helper() + utils() + shared(); }
        "#;
        let result = parse_relative_imports(code, "f/folder/script").unwrap();
        // Should only include relative imports, not external packages like lodash
        assert_eq!(result, vec!["f/folder/helper", "f/shared/lib", "f/utils"]);
    }

    #[test]
    fn test_relative_imports_with_ts_extension() {
        let code = r#"
        import { helper } from "./helper.ts";
        export async function main() { return helper(); }
        "#;
        let result = parse_relative_imports(code, "f/folder/script").unwrap();
        assert_eq!(result, vec!["f/folder/helper"]);
    }

    #[test]
    fn test_relative_imports_external_only() {
        let code = r#"
        import lodash from "lodash";
        import { something } from "@scope/package";
        export async function main() { return lodash.map([]); }
        "#;
        let result = parse_relative_imports(code, "f/folder/script").unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn test_relative_imports_deeply_nested() {
        let code = r#"
        import { a } from "../../a";
        import { b } from "../../../b";
        export async function main() { return a() + b(); }
        "#;
        let result = parse_relative_imports(code, "f/one/two/three/script").unwrap();
        assert_eq!(result, vec!["f/b", "f/one/a"]);
    }

    #[test]
    fn test_relative_imports_includes_re_exports() {
        // Barrel re-exports must be captured as relative imports — without
        // them, importers reaching helpers via a barrel file lose the edge in
        // the dependency tree and the dep job 404s on the sibling fetches.
        let code = r#"
        export * from "./types.ts";
        export { WorkflowError } from "./WorkflowError.ts";
        export * as factory from "./errorFactory.ts";
        export type { ErrorKind } from "./types-only.ts";
        "#;
        let result = parse_relative_imports(code, "f/lib/errors/index").unwrap();
        assert_eq!(
            result,
            vec![
                "f/lib/errors/WorkflowError",
                "f/lib/errors/errorFactory",
                "f/lib/errors/types",
                "f/lib/errors/types-only",
            ]
        );
    }

    #[test]
    fn test_parse_deno_sig_jsdoc_param_descriptions() {
        let code = r#"
/**
 * Greets someone.
 * @param {string} name - Who to greet
 * @param [times=1] How many
 *   times to say it
 * @param missing Not a parameter
 * @param ids One [id] | many
 * @returns nothing
 */
export async function main(name: string, times = 1, tags: string | string[], plain: string, ids: string) {}
"#;
        let sig = parse_deno_signature(code, false, false, None).unwrap();
        let otyps: Vec<_> = sig.args.iter().map(|a| a.otyp.as_deref()).collect();
        assert_eq!(
            otyps,
            vec![
                Some("Who to greet"),
                Some("How many times to say it"),
                Some("string | string[]"),
                None,
                None
            ]
        );
        // The job path (skip_dflt) does not read comments.
        let sig = parse_deno_signature(code, true, false, None).unwrap();
        let otyps: Vec<_> = sig.args.iter().map(|a| a.otyp.as_deref()).collect();
        assert_eq!(
            otyps,
            vec![None, None, Some("string | string[]"), None, None]
        );
    }
}
