//! Examples registry, templates and example links (ports of `exampleLink.test.ts`,
//! `problemTemplates.test.ts`, `examplesTextRoundTrip.test.ts`).

use openflume_app::state::example_link::*;
use openflume_app::state::examples::*;
use openflume_app::state::problem_templates::*;
use openflume_core::text::{parse_text, serialize_text};

#[test]
fn the_index_lists_fourteen_embedded_examples_in_four_groups() {
    let all = examples();
    assert_eq!(all.len(), 14, "every index entry has its file embedded");
    let groups: Vec<(String, usize)> = example_groups()
        .into_iter()
        .map(|(g, l)| (g, l.len()))
        .collect();
    assert_eq!(
        groups,
        [
            ("Verify-by-inspection".to_string(), 1),
            ("Applications".to_string(), 8),
            ("Benchmarks".to_string(), 3),
            ("Extensibility".to_string(), 2)
        ]
    );
}

#[test]
fn every_example_opens_and_round_trips_through_its_own_text_without_drift() {
    for ex in examples() {
        let config = ex.load().unwrap_or_else(|e| panic!("{}: {e}", ex.slug));
        let text = serialize_text(&config);
        let again = parse_text(&text);
        assert!(again.errors.is_empty(), "{}: {:?}", ex.slug, again.errors);
        assert_eq!(again.document.as_ref(), Some(&config), "{}", ex.slug);
        assert_eq!(
            serialize_text(again.document.as_ref().unwrap()),
            text,
            "{}",
            ex.slug
        );
        assert!(!config.nodes.is_empty(), "{}", ex.slug);
    }
}

#[test]
fn gives_every_shipped_example_a_unique_url_safe_slug() {
    let all = examples();
    let slugs: Vec<String> = all.iter().map(|e| example_slug(&e.name)).collect();
    let unique: std::collections::HashSet<_> = slugs.iter().collect();
    assert_eq!(unique.len(), slugs.len());
    for (e, slug) in all.iter().zip(&slugs) {
        assert_eq!(&e.slug, slug, "index.json slug follows the documented rule");
        assert!(
            slug.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        );
        assert!(!slug.starts_with('-') && !slug.ends_with('-'));
    }
}

#[test]
fn keeps_the_documented_slugs_stable() {
    assert_eq!(example_slug("Tank blowdown"), "tank-blowdown");
    assert_eq!(example_slug("Three-pipe junction"), "three-pipe-junction");
    assert_eq!(
        example_slug("Sanity: orifice hand-calc"),
        "sanity-orifice-hand-calc"
    );
    assert_eq!(
        example_slug("LOX/RP-1 thruster (combustor)"),
        "lox-rp-1-thruster-combustor"
    );
    assert_eq!(example_slug("A+B"), "a-plus-b");
    assert!(
        example_by_slug("TANK-BLOWDOWN").is_some(),
        "lookup is case-insensitive"
    );
}

#[test]
fn parses_fragments_and_plans_the_startup_link() {
    assert_eq!(
        parse_example_fragment("#example=tank-blowdown"),
        Some(ExampleLink::Example {
            slug: "tank-blowdown".into(),
            name: "Tank blowdown".into()
        })
    );
    assert_eq!(
        parse_example_fragment("example=tank-blowdown&x=1"),
        parse_example_fragment("#example=tank-blowdown")
    );
    assert_eq!(parse_example_fragment("#other=1"), None);
    assert_eq!(parse_example_fragment(""), None);
    assert_eq!(
        parse_example_fragment("#example=nope"),
        Some(ExampleLink::Unknown {
            slug: "nope".into()
        })
    );
    assert_eq!(
        build_example_url("https://x/app", "Tank blowdown"),
        "https://x/app#example=tank-blowdown"
    );

    let known = resolve_example_link("tank-blowdown");
    assert_eq!(
        plan_link(&known, true),
        LinkAction::Load("Tank blowdown".into())
    );
    assert_eq!(
        plan_link(&known, false),
        LinkAction::Confirm("Tank blowdown".into())
    );
    assert_eq!(
        plan_link(&resolve_example_link("nope"), true),
        LinkAction::Report("The link refers to an unknown example \"nope\".".into())
    );
}

#[test]
fn templates_have_unique_ids_labels_and_described_seeds() {
    let templates = problem_templates();
    assert_eq!(templates.len(), 6);
    let ids: std::collections::HashSet<_> = templates.iter().map(|t| &t.id).collect();
    let labels: std::collections::HashSet<_> = templates.iter().map(|t| &t.label).collect();
    assert_eq!((ids.len(), labels.len()), (6, 6));
    for t in &templates {
        assert!(!t.seeds.is_empty(), "{}", t.id);
        assert!(t.description.len() > 10, "{}", t.id);
    }
}

#[test]
fn every_template_builds_a_config_named_after_the_template() {
    for t in problem_templates() {
        let cfg = build_template_config(&t).unwrap_or_else(|e| panic!("{}: {e}", t.id));
        assert_eq!(cfg.meta.name, t.label);
        assert!(example_by_slug(&t.example_slug).is_some());
        // A template is a fresh deep copy: building twice never aliases.
        assert_eq!(cfg, build_template_config(&t).unwrap());
    }
}
