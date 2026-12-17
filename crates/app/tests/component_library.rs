//! Ports of `componentLibrary.test.ts`, `componentAuthoring.test.ts`,
//! `runPreflight.test.ts` and the scan / create parts of
//! `scripts/__tests__/serve.test.ts`, for the Rhai component library.

mod common;

use common::*;
use openflume_app::state::component_authoring::*;
use openflume_app::state::component_library::*;
use openflume_app::state::component_trust::*;
use openflume_app::state::library_scan::*;
use openflume_app::state::persistence::{KEY_TRUSTED_COMPONENTS, MemoryStorage, Storage};
use openflume_core::schema::{BranchComponent, NetworkConfig};
use serde_json::json;

/// `metadata.name = needle`; `pressure_drop` throws, so discovery calling it
/// would fail the parse.
const NEEDLE: &str = r#"const metadata = #{ name: "needle", label: "Needle", params: [#{ name: "K", "default": 2.0 }] };
fn pressure_drop(args) { throw "must not run during discovery"; }
"#;

fn needle_with_default(default: &str) -> String {
    NEEDLE.replace("2.0", default)
}

fn parsed(path: &str, source: &str) -> LocalComponent {
    parse_local_component(path, source, None).unwrap_or_else(|e| panic!("{e}"))
}

fn library(files: &[(&str, &str)]) -> ComponentLibrary {
    ComponentLibrary::from_scan(
        LibraryScan {
            entries: files
                .iter()
                .map(|(p, s)| LocalComponentSource {
                    path: p.to_string(),
                    source: s.to_string(),
                    modified_at: None,
                })
                .collect(),
            warnings: vec![],
        },
        "test",
    )
}

fn user_cfg(embedded: Option<&str>) -> NetworkConfig {
    let mut c = cfg("Preflight");
    c.branches[0].component = BranchComponent::UserComponent {
        component: "needle".into(),
        params: Some(Default::default()),
        area: None,
    };
    if let Some(code) = embedded {
        c.component_library = Some(
            serde_json::from_value(
                json!({ "needle": { "code": code, "format": "defineComponent" } }),
            )
            .unwrap(),
        );
    }
    c
}

// ── componentLibrary.test.ts ───────────────────────────────────────────

#[test]
fn captures_metadata_without_calling_pressure_drop() {
    let local = parsed("needle.component.rhai", NEEDLE);
    assert_eq!(local.key, "needle");
    let params = local.metadata.params.as_ref().unwrap();
    assert_eq!(params[0].name, "K");
    assert_eq!(params[0].default, 2.0);
}

#[test]
fn a_malformed_file_is_reported_and_does_not_hide_the_rest_of_the_library() {
    let lib = library(&[
        ("needle.component.rhai", NEEDLE),
        ("broken.component.rhai", "const metadata = #{ name: \"x\" "),
        ("nometa.component.rhai", "fn pressure_drop(args) { 0.0 }"),
        (
            "nofn.component.rhai",
            "const metadata = #{ name: \"nofn\" };",
        ),
        (
            "baddefault.component.rhai",
            "const metadata = #{ name: \"bd\", params: [#{ name: \"K\" }] };\nfn pressure_drop(args) { 0.0 }",
        ),
    ]);
    assert_eq!(
        lib.components
            .iter()
            .map(|c| c.key.as_str())
            .collect::<Vec<_>>(),
        ["needle"]
    );
    assert_eq!(lib.warnings.len(), 4, "{:?}", lib.warnings);
    assert!(
        lib.warnings
            .iter()
            .any(|w| w.contains("broken.component.rhai"))
    );
    assert!(
        lib.warnings
            .iter()
            .any(|w| w.contains("finite numeric default")),
        "{:?}",
        lib.warnings
    );
}

#[test]
fn sorts_by_key_and_keeps_the_first_path_for_a_duplicate_key() {
    let other = NEEDLE.replace("needle", "alpha");
    let lib = library(&[
        ("z-needle.component.rhai", NEEDLE),
        ("b-needle.component.rhai", &needle_with_default("5.0")),
        ("alpha.component.rhai", &other),
    ]);
    let keys: Vec<_> = lib.components.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(keys, ["alpha", "needle"]);
    assert_eq!(lib.find("needle").unwrap().path, "b-needle.component.rhai");
    assert!(
        lib.warnings
            .iter()
            .any(|w| w.contains("z-needle.component.rhai"))
    );
}

#[test]
fn a_failed_scan_retains_the_last_listing() {
    let lib = library(&[("needle.component.rhai", NEEDLE)]);
    let down = lib.unavailable("could not read the library folder");
    assert_eq!(down.status, LibraryStatus::Unavailable);
    assert_eq!(
        down.error.as_deref(),
        Some("could not read the library folder")
    );
    assert_eq!(down.components.len(), 1);
}

#[test]
fn builds_a_palette_tool_id_and_user_component_defaults_from_metadata() {
    let local = parsed("needle.component.rhai", NEEDLE);
    let tool = local_component_tool_id(&local.key);
    assert_eq!(tool, "userComponent:needle");
    assert_eq!(
        local_component_key_from_tool(&tool).as_deref(),
        Some("needle")
    );
    let comps = vec![local.clone()];
    assert_eq!(local_component_for_tool(Some(&tool), &comps), Some(&local));
    let BranchComponent::UserComponent {
        component,
        params,
        area,
    } = component_instance_defaults(&local)
    else {
        panic!("a user component");
    };
    assert_eq!(component, "needle");
    assert_eq!(params.unwrap().get("K"), Some(&2.0));
    assert_eq!(area, Some(openflume_core::schema::Param::Value(0.001)));
}

#[test]
fn tool_ids_round_trip_keys_that_need_escaping() {
    for key in ["a b", "a/b:c", "näl", "x%y", "k.1-2_3"] {
        let tool = local_component_tool_id(key);
        assert!(!tool[LOCAL.len()..].contains([' ', '/', ':']), "{tool}");
        assert_eq!(local_component_key_from_tool(&tool).as_deref(), Some(key));
    }
    assert_eq!(local_component_key_from_tool("pipe"), None);
    assert_eq!(local_component_key_from_tool("userComponent:%zz"), None);
}
const LOCAL: &str = "userComponent:";

#[test]
fn resolve_branch_tool_distinguishes_builtin_local_and_stale() {
    let local = parsed("needle.component.rhai", NEEDLE);
    let comps = vec![local.clone()];
    assert_eq!(resolve_branch_tool(None, &comps), ResolvedTool::None);
    assert_eq!(
        resolve_branch_tool(Some("pipe"), &comps),
        ResolvedTool::Builtin("pipe")
    );
    assert_eq!(
        resolve_branch_tool(Some("userComponent:needle"), &comps),
        ResolvedTool::Local(&local)
    );
    assert_eq!(
        resolve_branch_tool(Some("userComponent:gone"), &comps),
        ResolvedTool::StaleLocal(Some("gone".into()))
    );
}

#[test]
fn hashes_deterministically_embeds_only_missing_references_and_compares_trust() {
    assert_eq!(component_source_hash(NEEDLE), component_source_hash(NEEDLE));
    assert_ne!(
        component_source_hash(&format!("{NEEDLE}\n")),
        component_source_hash(NEEDLE)
    );
    let lib = library(&[("needle.component.rhai", NEEDLE)]);
    let mut c = user_cfg(None);
    assert!(embed_referenced_components(&mut c, &lib.components).is_empty());
    let entry = &c.component_library.as_ref().unwrap()["needle"];
    assert_eq!(entry.code, NEEDLE);
    assert_eq!(
        entry.format,
        Some(openflume_core::schema::ComponentSourceFormat::DefineComponent)
    );
    assert_eq!(entry.metadata, Some(lib.components[0].metadata.clone()));
    assert_eq!(
        compare_embedded_components(c.component_library.as_ref(), &lib)[0].status,
        TrustStatus::Match
    );
    c.component_library.as_mut().unwrap()["needle"]
        .code
        .push('\n');
    assert_eq!(
        compare_embedded_components(c.component_library.as_ref(), &lib)[0].status,
        TrustStatus::Mismatch
    );
}

#[test]
fn embedding_retains_existing_embedded_source_and_reports_unavailable_keys() {
    let lib = library(&[("needle.component.rhai", NEEDLE)]);
    let mut c = user_cfg(Some("// embedded earlier"));
    assert!(embed_referenced_components(&mut c, &lib.components).is_empty());
    assert_eq!(
        c.component_library.as_ref().unwrap()["needle"].code,
        "// embedded earlier"
    );
    let mut none = user_cfg(None);
    assert_eq!(embed_referenced_components(&mut none, &[]), ["needle"]);
}

#[test]
fn uses_embedded_metadata_for_existing_branches_and_reports_local_drift() {
    let embedded = needle_with_default("7.0");
    let local = parsed("needle.component.rhai", NEEDLE);
    let embedded_parsed = parsed("embedded.component.rhai", &embedded);
    let mut c = user_cfg(None);
    c.component_library = Some(
        serde_json::from_value(json!({ "needle": {
            "code": embedded, "format": "defineComponent",
            "metadata": serde_json::to_value(&embedded_parsed.metadata).unwrap()
        } }))
        .unwrap(),
    );
    let d = resolve_user_component_descriptor(
        "needle",
        c.component_library.as_ref(),
        std::slice::from_ref(&local),
    );
    assert_eq!(d.source, DescriptorSource::Embedded);
    assert_eq!(d.metadata.unwrap().params.unwrap()[0].default, 7.0);
    assert!(d.drift);
    assert_eq!(d.local.as_ref(), Some(&local));
    assert_eq!(d.error, None);
}

#[test]
fn descriptor_falls_back_to_local_then_missing_and_flags_absent_metadata() {
    let local = parsed("needle.component.rhai", NEEDLE);
    let comps = std::slice::from_ref(&local);
    let d = resolve_user_component_descriptor("needle", None, comps);
    assert_eq!(d.source, DescriptorSource::Local);
    assert!(!d.drift);
    assert_eq!(
        resolve_user_component_descriptor("zzz", None, comps).source,
        DescriptorSource::Missing
    );
    let c = user_cfg(Some(NEEDLE));
    let d = resolve_user_component_descriptor("needle", c.component_library.as_ref(), comps);
    assert!(d.error.unwrap().contains("no stored metadata"));
    assert!(!d.drift, "identical source is not drift");
}

#[test]
fn remembers_trust_by_source_hash_and_reprompts_when_code_changes() {
    let storage = MemoryStorage::default();
    let first = component_source_trust_hash(NEEDLE);
    assert_eq!(first.len(), 64);
    remember_component_source_trust(&storage, [first.clone()]);
    assert!(is_component_source_trusted(&storage, &first));
    assert!(!is_component_source_trusted(
        &storage,
        &component_source_trust_hash(&format!("{NEEDLE}\n"))
    ));
    // Remembering is a set union, stored sorted.
    remember_component_source_trust(&storage, ["0".repeat(64)]);
    assert!(is_component_source_trusted(&storage, &first));
}

#[test]
fn malformed_storage_is_untrusted_without_failing() {
    let storage = MemoryStorage::default();
    storage.set(KEY_TRUSTED_COMPONENTS, "{bad").unwrap();
    let hash = component_source_trust_hash(NEEDLE);
    assert!(!is_component_source_trusted(&storage, &hash));
    remember_component_source_trust(&storage, [hash.clone()]);
    assert!(is_component_source_trusted(&storage, &hash));
}

#[test]
fn trust_storage_that_refuses_writes_does_not_panic() {
    struct Refusing;
    impl Storage for Refusing {
        fn get(&self, _: &str) -> Option<String> {
            None
        }
        fn set(
            &self,
            _: &str,
            _: &str,
        ) -> Result<(), openflume_app::state::persistence::StorageError> {
            Err(openflume_app::state::persistence::StorageError(
                "blocked".into(),
            ))
        }
        fn remove(&self, _: &str) {}
    }
    let hash = component_source_trust_hash(NEEDLE);
    remember_component_source_trust(&Refusing, [hash.clone()]);
    assert!(!is_component_source_trusted(&Refusing, &hash));
}

// ── runPreflight.test.ts ───────────────────────────────────────────────

const EMBEDDED: &str = "const metadata = #{ name: \"needle\" };\nfn pressure_drop(args) { 0.0 }\n";
const LOCAL_SRC: &str = "const metadata = #{ name: \"needle\" };\nfn pressure_drop(args) { 1.0 }\n";

fn errors(r: PreflightResult) -> Vec<String> {
    match r {
        PreflightResult::Errors(e) => e,
        PreflightResult::Ok(_) => panic!("expected preflight errors"),
    }
}

#[test]
fn preflight_returns_a_validated_clone_and_leaves_the_input_untouched() {
    let input = cfg("Preflight");
    let r = prepare_run_config(
        &input,
        &ComponentLibrary::default(),
        &MemoryStorage::default(),
        &PreflightOptions::manual_run(),
    );
    let PreflightResult::Ok(clone) = r else {
        panic!("preflight should pass: {r:?}");
    };
    assert_eq!(*clone, input);
}

#[test]
fn preflight_reports_validation_errors_instead_of_a_config() {
    let mut c = cfg("Preflight");
    c.branches[0].to = "nowhere".into();
    let e = errors(prepare_run_config(
        &c,
        &ComponentLibrary::default(),
        &MemoryStorage::default(),
        &PreflightOptions::manual_run(),
    ));
    assert!(e.join(" ").contains("nowhere"), "{e:?}");
}

#[test]
fn blocks_embedded_code_that_differs_from_the_local_copy_and_is_not_trusted() {
    let lib = library(&[("needle.component.rhai", LOCAL_SRC)]);
    let e = errors(prepare_run_config(
        &user_cfg(Some(EMBEDDED)),
        &lib,
        &MemoryStorage::default(),
        &PreflightOptions::manual_run(),
    ));
    assert_eq!(e.len(), 1);
    assert!(
        e[0].starts_with("Run blocked: embedded component code is not trusted (needle)."),
        "{}",
        e[0]
    );
    assert!(e[0].contains("approve its component code before running"));
}

#[test]
fn allows_embedded_code_the_user_has_approved() {
    let lib = library(&[("needle.component.rhai", LOCAL_SRC)]);
    let storage = MemoryStorage::default();
    remember_component_source_trust(&storage, [component_source_trust_hash(EMBEDDED)]);
    let r = prepare_run_config(
        &user_cfg(Some(EMBEDDED)),
        &lib,
        &storage,
        &PreflightOptions::manual_run(),
    );
    assert!(matches!(r, PreflightResult::Ok(_)), "{r:?}");
}

#[test]
fn allows_embedded_code_that_matches_the_local_library_copy() {
    let lib = library(&[("needle.component.rhai", EMBEDDED)]);
    let r = prepare_run_config(
        &user_cfg(Some(EMBEDDED)),
        &lib,
        &MemoryStorage::default(),
        &PreflightOptions::manual_run(),
    );
    assert!(matches!(r, PreflightResult::Ok(_)), "{r:?}");
}

#[test]
fn bundled_component_sources_are_trusted_without_approval() {
    // The shipped example-resistance source embedded in a model that has no
    // local copy of it (not in the library, never approved).
    let (_, source) = bundled_sources()
        .into_iter()
        .find(|(n, _)| n.starts_with("example-resistance"))
        .unwrap();
    assert!(is_bundled_component_source(source));
    assert!(!is_bundled_component_source(EMBEDDED));
    let mut c = user_cfg(Some(source));
    if let BranchComponent::UserComponent { component, .. } = &mut c.branches[0].component {
        *component = "needle".into();
    }
    let lib = ComponentLibrary::default();
    assert!(untrusted_embedded_components(&c, &lib, &MemoryStorage::default()).is_empty());
}

#[test]
fn every_bundled_example_runs_without_a_trust_prompt() {
    // Embedded component sources shipped with an example are bundled (none of
    // the current `.fn` examples embeds one; the library files cover the
    // TypeScript "Extension" examples' components).
    use openflume_app::state::examples::examples;
    let lib = ComponentLibrary::default();
    for ex in examples() {
        let c = ex.load().unwrap();
        assert!(
            untrusted_embedded_components(&c, &lib, &MemoryStorage::default()).is_empty(),
            "{}",
            ex.name
        );
    }
}

#[test]
fn embeds_a_referenced_local_component_into_the_returned_clone_by_default() {
    let lib = library(&[("needle.component.rhai", LOCAL_SRC)]);
    let input = user_cfg(None);
    let PreflightResult::Ok(clone) = prepare_run_config(
        &input,
        &lib,
        &MemoryStorage::default(),
        &PreflightOptions::manual_run(),
    ) else {
        panic!("should pass");
    };
    assert_eq!(
        clone.component_library.as_ref().unwrap()["needle"].code,
        LOCAL_SRC
    );
    assert!(input.component_library.is_none());
}

#[test]
fn reports_a_referenced_but_unembedded_component_when_embedding_is_disabled() {
    // Sweep jobs are hash-pinned at creation and cannot have their base
    // rewritten at execute time, so they need the error, not the embed.
    let lib = library(&[("needle.component.rhai", LOCAL_SRC)]);
    let e = errors(prepare_run_config(
        &user_cfg(None),
        &lib,
        &MemoryStorage::default(),
        &PreflightOptions::sweep(),
    ));
    assert!(e[0].contains("\"needle\" is not embedded"), "{}", e[0]);
}

#[test]
fn reports_a_referenced_component_that_is_neither_embedded_nor_local() {
    let e = errors(prepare_run_config(
        &user_cfg(None),
        &ComponentLibrary::default(),
        &MemoryStorage::default(),
        &PreflightOptions::manual_run(),
    ));
    assert!(e[0].contains("unavailable from the local"), "{}", e[0]);
}

#[test]
fn the_load_prompt_names_each_untrusted_component() {
    let lib = library(&[("needle.component.rhai", LOCAL_SRC)]);
    let c = user_cfg(Some(EMBEDDED));
    let untrusted = untrusted_embedded_components(&c, &lib, &MemoryStorage::default());
    assert_eq!(untrusted.len(), 1);
    let m = trust_prompt_message(&untrusted);
    assert!(m.contains("\"needle\" (differs from local code)"), "{m}");
    let c = user_cfg(Some(EMBEDDED));
    let untrusted =
        untrusted_embedded_components(&c, &ComponentLibrary::default(), &MemoryStorage::default());
    assert!(trust_prompt_message(&untrusted).contains("(not in the local library)"));
}

// ── componentAuthoring.test.ts ─────────────────────────────────────────

fn draft() -> ComponentDraft {
    ComponentDraft {
        name: "trim.k-factor".into(),
        label: "Trim K-factor".into(),
        description: "A deterministic test component.".into(),
        version: "1.0.0".into(),
        params: r#"[{"name":"K","default":2,"min":0}]"#.into(),
        pressure_drop_body: "args.params.K * args.mdot * abs(args.mdot)".into(),
        heat_body: String::new(),
    }
}

#[test]
fn sanitizes_names_into_component_filenames() {
    assert_eq!(
        suggested_component_file_name(" My Valve / Rev 2 "),
        "my-valve-rev-2.component.rhai"
    );
    assert_eq!(
        suggested_component_file_name("..."),
        "component.component.rhai"
    );
    // The slug rule of the companion server: no dots, single hyphens, <= 64.
    assert_eq!(
        suggested_component_file_stem("trim.k-factor"),
        "trim-k-factor"
    );
    assert_eq!(suggested_component_file_stem(&"a".repeat(80)).len(), 64);
    assert!(is_valid_component_file_name(
        &suggested_component_file_stem(&format!("{}-", "a".repeat(63)))
    ));
}

#[test]
fn generates_deterministic_readable_source_that_parses_without_running_pressure_drop() {
    let d = draft();
    let v = validate_component_draft(&d);
    assert!(v.errors.is_empty(), "{:?}", v.errors);
    let first = v.source.expect("valid draft yields source");
    assert_eq!(
        validate_component_draft(&d).source.as_deref(),
        Some(first.as_str())
    );
    assert!(first.contains("const metadata = #{"), "{first}");
    assert!(first.contains("fn pressure_drop(args) {"), "{first}");
    assert!(
        !first.contains("fn heat"),
        "an empty heat body omits heat()"
    );
    assert!(first.contains("\"default\": 2.0, min: 0.0"), "{first}");
    // The library parses it and recovers the metadata.
    let local = parsed("trim-k-factor.component.rhai", &first);
    assert_eq!(local.key, "trim.k-factor");
    assert_eq!(local.metadata.label.as_deref(), Some("Trim K-factor"));
    assert_eq!(local.metadata.params.as_ref().unwrap()[0].min, Some(0.0));
}

#[test]
fn the_default_draft_and_a_heat_body_produce_valid_source() {
    let mut d = default_draft();
    assert!(validate_component_draft(&d).source.is_some());
    d.heat_body = "args.params.K * args.cp".into();
    let v = validate_component_draft(&d);
    let src = v.source.expect("valid with a heat body");
    assert!(src.contains("fn heat(args) {"));
    assert!(parsed("x.component.rhai", &src).metadata.name == "my-k-factor");
}

#[test]
fn quoting_and_float_formatting_survive_a_round_trip() {
    let mut d = draft();
    d.label = "Say \"hi\"\\there".into();
    d.description = "two\nlines".into();
    d.params = r#"[{"name":"a","unit":"1/s","default":1e-6,"min":1e-12,"max":1e9},{"name":"b","default":-3.5}]"#.into();
    let src = validate_component_draft(&d).source.expect("valid");
    let local = parsed("q.component.rhai", &src);
    assert_eq!(local.metadata.label.as_deref(), Some("Say \"hi\"\\there"));
    assert_eq!(local.metadata.description.as_deref(), Some("two\nlines"));
    let p = local.metadata.params.unwrap();
    assert_eq!(
        (p[0].default, p[0].min, p[0].max),
        (1e-6, Some(1e-12), Some(1e9))
    );
    assert_eq!(p[0].unit.as_deref(), Some("1/s"));
    assert_eq!(p[1].default, -3.5);
}

#[test]
fn validates_keys_parameter_json_and_bounds_and_required_pressure_body() {
    let mut d = draft();
    d.name = "bad key".into();
    d.pressure_drop_body = String::new();
    let v = validate_component_draft(&d);
    assert!(v.error(DraftField::Name).unwrap().contains("letters"));
    assert!(
        v.error(DraftField::PressureDropBody)
            .unwrap()
            .contains("required")
    );
    assert!(v.source.is_none());

    let with_params = |p: &str| {
        let mut d = draft();
        d.params = p.into();
        validate_component_draft(&d)
    };
    assert!(
        with_params(r#"[{"name":"K","default":3,"max":2}]"#)
            .error(DraftField::Params)
            .unwrap()
            .contains("within its bounds")
    );
    assert!(
        with_params(r#"[{"name":"K","default":null}]"#)
            .error(DraftField::Params)
            .unwrap()
            .contains("finite number")
    );
    for (text, needle) in [
        ("{", "valid JSON"),
        ("{}", "JSON array"),
        ("[1]", "must be an object"),
        (
            r#"[{"name":"K","default":1,"bogus":2}]"#,
            "unknown field \"bogus\"",
        ),
        (r#"[{"name":"K K","default":1}]"#, "letters, numbers"),
        (r#"[{"name":"K"}]"#, "requires a finite numeric default"),
        (
            r#"[{"name":"K","default":1},{"name":"K","default":1}]"#,
            "duplicated",
        ),
        (
            r#"[{"name":"K","default":1,"min":3,"max":2}]"#,
            "min cannot exceed max",
        ),
        (
            r#"[{"name":"K","default":1,"label":4}]"#,
            "label must be a string",
        ),
    ] {
        let e = with_params(text);
        let msg = e
            .error(DraftField::Params)
            .unwrap_or_else(|| panic!("{text}: no error"));
        assert!(msg.contains(needle), "{text}: {msg}");
    }
    assert!(with_params("").source.is_some(), "no parameters is allowed");
}

#[test]
fn reports_function_syntax_errors_without_evaluating_them() {
    let mut d = draft();
    d.pressure_drop_body = "let x = ;".into();
    let v = validate_component_draft(&d);
    assert!(v.source.is_none());
    let msg = v
        .error(DraftField::PressureDropBody)
        .expect("syntax error reported");
    assert!(msg.starts_with("Invalid function body"), "{msg}");
    assert!(
        msg.contains("line 1"),
        "line numbers are relative to the body: {msg}"
    );

    let mut d = draft();
    d.heat_body = "let y = (".into();
    assert!(
        validate_component_draft(&d)
            .error(DraftField::HeatBody)
            .unwrap()
            .contains("Invalid function body")
    );
}

#[test]
fn a_body_that_closes_the_function_early_is_rejected_by_the_library_parse() {
    let mut d = draft();
    d.pressure_drop_body = "0.0 }\nfn heat(args) { 1.0 ".into();
    // Wrapper balances, but the generated file defines extra top-level code; the
    // form must not accept anything the library would not parse back.
    let v = validate_component_draft(&d);
    if let Some(src) = &v.source {
        assert!(parse_local_component("x.component.rhai", src, None).is_ok());
    }
}

#[test]
fn preview_needs_valid_parameter_json() {
    let mut d = draft();
    assert!(
        preview_component_source(&d)
            .unwrap()
            .contains("fn pressure_drop")
    );
    d.params = "[".into();
    assert!(preview_component_source(&d).is_err());
}

// ── serve.test.ts: scan limits and name rules ──────────────────────────

fn scan(files: &[(&str, u64)], limits: ScanLimits) -> LibraryScan {
    let mut set = CandidateSet::new(limits);
    for (rel, size) in files {
        set.push(Candidate {
            rel: rel.to_string(),
            size: *size,
            payload: (),
        });
    }
    set.finish(|c| Some((format!("src:{}", c.rel), None)))
}

fn paths(s: &LibraryScan) -> Vec<&str> {
    s.entries.iter().map(|e| e.path.as_str()).collect()
}

#[test]
fn skips_files_over_the_per_file_size_limit_with_a_warning() {
    let s = scan(
        &[
            ("ok.component.rhai", 30),
            ("huge.component.rhai", MAX_COMPONENT_FILE_BYTES + 3),
        ],
        ScanLimits::default(),
    );
    assert_eq!(paths(&s), ["ok.component.rhai"]);
    assert_eq!(s.warnings.len(), 1);
    assert!(s.warnings[0].contains("huge.component.rhai"));
    assert!(s.warnings[0].contains(&MAX_COMPONENT_FILE_BYTES.to_string()));
}

#[test]
fn serves_a_file_exactly_at_the_per_file_size_limit() {
    let s = scan(
        &[("max.component.rhai", MAX_COMPONENT_FILE_BYTES)],
        ScanLimits::default(),
    );
    assert_eq!(paths(&s), ["max.component.rhai"]);
    assert!(s.warnings.is_empty());
}

#[test]
fn applies_the_count_limit_deterministically_in_sorted_path_order() {
    let limits = ScanLimits {
        max_files: 2,
        ..Default::default()
    };
    // Enumeration order must not matter.
    let a = scan(
        &[
            ("c.component.rhai", 1),
            ("a.component.rhai", 1),
            ("b.component.rhai", 1),
        ],
        limits,
    );
    let b = scan(
        &[
            ("a.component.rhai", 1),
            ("b.component.rhai", 1),
            ("c.component.rhai", 1),
        ],
        limits,
    );
    assert_eq!(paths(&a), ["a.component.rhai", "b.component.rhai"]);
    assert_eq!(a.warnings.len(), 1);
    assert!(a.warnings[0].contains("count limit") && a.warnings[0].contains("first 2 of 3"));
    assert_eq!(a, b);
}

#[test]
fn applies_the_aggregate_byte_limit_omitting_the_rest_with_a_warning() {
    let limits = ScanLimits {
        max_total_bytes: 25,
        ..Default::default()
    };
    let s = scan(
        &[
            ("a.component.rhai", 10),
            ("b.component.rhai", 10),
            ("c.component.rhai", 10),
        ],
        limits,
    );
    assert_eq!(paths(&s), ["a.component.rhai", "b.component.rhai"]);
    assert_eq!(s.warnings.len(), 1);
    assert!(s.warnings[0].contains("Aggregate size limit") && s.warnings[0].contains("25"));
    assert!(
        s.warnings[0].contains("this and 0 later"),
        "{}",
        s.warnings[0]
    );
}

#[test]
fn an_unreadable_file_is_skipped_without_counting_toward_the_aggregate() {
    let mut set = CandidateSet::new(ScanLimits {
        max_total_bytes: 15,
        ..Default::default()
    });
    for rel in ["a", "b", "c"] {
        set.push(Candidate {
            rel: rel.into(),
            size: 10,
            payload: (),
        });
    }
    let s = set.finish(|c| (c.rel != "a").then(|| (String::new(), None)));
    assert_eq!(
        paths(&s),
        ["b"],
        "a vanished; b fits; c would exceed 15 bytes"
    );
}

#[test]
fn accepts_slug_like_file_names_and_rejects_everything_else() {
    for ok in ["a", "pump", "pump-2", "a1-b2", "0"] {
        assert!(is_valid_component_file_name(ok), "{ok}");
    }
    assert!(is_valid_component_file_name(&"x".repeat(64)));
    for bad in [
        "",
        "..",
        "../evil",
        "a/b",
        "a\\b",
        "Foo",
        "foo bar",
        "foo_bar",
        "foo.component",
        "foo.component.rhai",
        "-foo",
        "foo-",
        "foo--bar",
        "é",
    ] {
        assert!(!is_valid_component_file_name(bad), "{bad:?}");
    }
    assert!(!is_valid_component_file_name(&"x".repeat(65)));
}

// ── stored components (web library; native imports) ────────────────────

#[test]
fn the_bundled_library_parses_and_lists_every_shipped_component() {
    let storage = MemoryStorage::default();
    let lib = ComponentLibrary::from_scan(scan_bundled_and_stored(&storage), "bundled");
    assert!(lib.warnings.is_empty(), "{:?}", lib.warnings);
    let keys: Vec<_> = lib.components.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "dome-regulator",
            "example-resistance",
            "heated-resistance",
            "re-k-factor"
        ]
    );
    assert!(
        lib.find("heated-resistance")
            .unwrap()
            .metadata
            .params
            .as_ref()
            .unwrap()
            .len()
            == 4
    );
}

#[test]
fn creates_a_stored_component_and_refuses_to_overwrite() {
    let storage = MemoryStorage::default();
    let made = create_stored_component(&storage, "unit-pump", NEEDLE).unwrap();
    assert_eq!(made.path, "unit-pump.component.rhai");
    let lib = ComponentLibrary::from_scan(scan_bundled_and_stored(&storage), "web");
    assert!(lib.find("needle").is_some());
    assert_eq!(lib.find("needle").unwrap().path, "unit-pump.component.rhai");
    let again = create_stored_component(&storage, "unit-pump", "changed").unwrap_err();
    assert!(matches!(again, LibraryCreateError::Duplicate(_)), "{again}");
    // The original is untouched.
    let lib = ComponentLibrary::from_scan(scan_bundled_and_stored(&storage), "web");
    assert_eq!(lib.find("needle").unwrap().source, NEEDLE);
    // A bundled file name is taken too.
    assert!(matches!(
        create_stored_component(&storage, "example-resistance", NEEDLE),
        Err(LibraryCreateError::Duplicate(_))
    ));
}

#[test]
fn rejects_invalid_names_and_oversized_sources_before_storing() {
    let storage = MemoryStorage::default();
    for bad in ["../evil", "Foo", "a.b", ""] {
        assert!(
            matches!(
                create_stored_component(&storage, bad, NEEDLE),
                Err(LibraryCreateError::InvalidName(_))
            ),
            "{bad}"
        );
    }
    let big = "x".repeat(MAX_COMPONENT_SOURCE_BYTES + 1);
    assert!(matches!(
        create_stored_component(&storage, "big", &big),
        Err(LibraryCreateError::TooLarge(_))
    ));
    assert!(
        storage.get(KEY_USER_COMPONENTS).is_none(),
        "nothing was written"
    );
}

#[test]
fn a_stored_component_can_be_removed_but_a_bundled_one_cannot() {
    let storage = MemoryStorage::default();
    create_stored_component(&storage, "mine", NEEDLE).unwrap();
    assert!(remove_stored_component(&storage, "mine.component.rhai"));
    assert!(!remove_stored_component(&storage, "mine.component.rhai"));
    assert!(!remove_stored_component(
        &storage,
        "example-resistance.component.rhai"
    ));
    assert!(is_bundled_path("example-resistance.component.rhai"));
}

// ── store integration ──────────────────────────────────────────────────

fn store_with_library(files: &[(&str, &str)]) -> openflume_app::state::store::Store {
    let mut s = store();
    s.set_library(library(files));
    s
}

#[test]
fn connecting_with_a_library_tool_creates_and_embeds_in_one_undo_step() {
    let mut s = store_with_library(&[("needle.component.rhai", NEEDLE)]);
    let depth = s.undo_depth();
    let id = s
        .connect_branch_with_tool("A", "B", "userComponent:needle")
        .unwrap();
    ok(&s);
    assert_eq!(s.undo_depth(), depth + 1);
    let b = s.config().branches.iter().find(|b| b.id == id).unwrap();
    let BranchComponent::UserComponent {
        component, params, ..
    } = &b.component
    else {
        panic!("user component");
    };
    assert_eq!(component, "needle");
    assert_eq!(params.as_ref().unwrap()["K"], 2.0);
    assert_eq!(
        s.config().component_library.as_ref().unwrap()["needle"].code,
        NEEDLE
    );
    s.undo();
    assert!(s.config().component_library.is_none());
    assert_eq!(s.config().branches.len(), 1);
}

#[test]
fn a_stale_library_tool_cannot_create_a_branch_and_is_disarmed() {
    let mut s = store_with_library(&[("needle.component.rhai", NEEDLE)]);
    s.set_branch_tool(Some("userComponent:needle".into()));
    assert_eq!(s.view.branch_tool.as_deref(), Some("userComponent:needle"));
    s.set_branch_tool(Some("userComponent:gone".into()));
    assert_eq!(s.view.branch_tool, None, "arming a stale tool is refused");
    s.set_branch_tool(Some("userComponent:needle".into()));
    s.set_library(ComponentLibrary::default());
    assert_eq!(
        s.view.branch_tool, None,
        "losing the component disarms the tool"
    );
    let e = s
        .connect_branch_with_tool("A", "B", "userComponent:needle")
        .unwrap_err();
    assert!(e.contains("no longer available"), "{e}");
    assert_eq!(s.config().branches.len(), 1);
}

#[test]
fn builtin_tools_pass_through_connect_with_tool() {
    let mut s = store_with_library(&[]);
    let id = s.connect_branch_with_tool("A", "B", "valve").unwrap();
    assert_eq!(
        s.config()
            .branches
            .iter()
            .find(|b| b.id == id)
            .unwrap()
            .component
            .type_name(),
        "valve"
    );
    assert!(s.connect_branch_with_tool("A", "A", "valve").is_err());
}

#[test]
fn updating_from_local_re_embeds_and_keeps_existing_parameter_values() {
    let mut s = store_with_library(&[("needle.component.rhai", NEEDLE)]);
    let id = s
        .connect_branch_with_tool("A", "B", "userComponent:needle")
        .unwrap();
    s.update_branch(id.as_str(), |b| {
        if let BranchComponent::UserComponent { params, .. } = &mut b.component {
            params.as_mut().unwrap().insert("K".into(), 9.0);
        }
    });
    // The library copy gains a parameter and a new default.
    let v2 = NEEDLE.replace(
        "params: [#{ name: \"K\", \"default\": 2.0 }]",
        "params: [#{ name: \"K\", \"default\": 3.0 }, #{ name: \"L\", \"default\": 4.0 }]",
    );
    s.set_library(library(&[("needle.component.rhai", &v2)]));
    assert!(s.update_embedded_component_from_local("needle"));
    ok(&s);
    let BranchComponent::UserComponent { params, .. } = &s
        .config()
        .branches
        .iter()
        .find(|b| b.id == id)
        .unwrap()
        .component
    else {
        panic!()
    };
    let p = params.as_ref().unwrap();
    assert_eq!(p["K"], 9.0, "an edited value survives");
    assert_eq!(p["L"], 4.0, "a new parameter gets its default");
    assert_eq!(
        s.config().component_library.as_ref().unwrap()["needle"].code,
        v2
    );
    assert!(!s.update_embedded_component_from_local("missing"));
}

#[test]
fn use_local_component_switches_a_branch_and_embeds_its_source() {
    let mut s = store_with_library(&[("needle.component.rhai", NEEDLE)]);
    let depth = s.undo_depth();
    assert!(s.use_local_component("b1", "needle"));
    ok(&s);
    assert_eq!(s.undo_depth(), depth + 1);
    let b = &s.config().branches[0];
    assert!(
        matches!(&b.component, BranchComponent::UserComponent { component, .. } if component == "needle")
    );
    assert!(
        s.config()
            .component_library
            .as_ref()
            .unwrap()
            .contains_key("needle")
    );
    assert!(!s.use_local_component("b1", "missing"));
}

// ── import ─────────────────────────────────────────────────────────────

#[test]
fn import_checks_the_file_name_source_and_key_before_creating() {
    let lib = library(&[("needle.component.rhai", NEEDLE)]);
    let other = NEEDLE.replace("needle", "other");
    assert_eq!(
        prepare_import("My Part.component.rhai", &other, &lib).as_deref(),
        Ok("my-part")
    );
    assert_eq!(
        prepare_import("plain.rhai", &other, &lib).as_deref(),
        Ok("plain")
    );
    let e = prepare_import("notes.txt", &other, &lib).unwrap_err();
    assert!(e.contains("ends in .component.rhai"), "{e}");
    let e = prepare_import("x.component.rhai", "fn pressure_drop(", &lib).unwrap_err();
    assert!(e.contains("x.component.rhai"), "{e}");
    let e = prepare_import("dup.component.rhai", NEEDLE, &lib).unwrap_err();
    assert!(e.contains("already used by needle.component.rhai"), "{e}");
    let e = prepare_import("needle.component.rhai", &other, &lib).unwrap_err();
    assert!(e.contains("already exists"), "{e}");
}
