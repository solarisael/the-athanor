use hearth_ids::{CommonsOrRoomKey, PositiveId, RoomKey};
use lessons::store;
use lessons::triggers::{CompiledTrigger, Match, Outcome, Surface, TriggerSpec};
use serde_json::{Value, json};
use sqlx::PgPool;

const LANGUAGES: [&str; 34] = [
    "rust",
    "typescript",
    "tsx",
    "javascript",
    "python",
    "sql",
    "astro",
    "svelte",
    "toml",
    "yaml",
    "kdl",
    "jsonc",
    "prisma",
    "go",
    "css",
    "html",
    "gdscript",
    "glsl",
    "wgsl",
    "markdown",
    "php",
    "lean",
    "bash",
    "shell",
    "powershell",
    "bend",
    "nix",
    "c",
    "cpp",
    "csharp",
    "java",
    "lua",
    "ruby",
    "zig",
];

/// Every extension with the complete set of languages that admit it.
const EXTENSIONS: &[(&str, &[&str])] = &[
    ("rs", &["rust"]),
    ("ts", &["typescript"]),
    ("mts", &["typescript"]),
    ("cts", &["typescript"]),
    ("tsx", &["typescript", "tsx"]),
    ("js", &["javascript"]),
    ("jsx", &["javascript"]),
    ("mjs", &["javascript"]),
    ("cjs", &["javascript"]),
    ("py", &["python"]),
    ("sql", &["sql"]),
    ("astro", &["astro"]),
    ("svelte", &["svelte"]),
    ("toml", &["toml"]),
    ("yaml", &["yaml"]),
    ("yml", &["yaml"]),
    ("kdl", &["kdl"]),
    ("jsonc", &["jsonc"]),
    ("prisma", &["prisma"]),
    ("go", &["go"]),
    ("css", &["css"]),
    ("scss", &["css"]),
    ("html", &["html"]),
    ("htm", &["html"]),
    ("jinja", &["html"]),
    ("j2", &["html"]),
    ("gd", &["gdscript"]),
    ("glsl", &["glsl"]),
    ("wgsl", &["wgsl"]),
    ("md", &["markdown"]),
    ("php", &["php"]),
    ("lean", &["lean"]),
    ("bash", &["bash"]),
    ("sh", &["bash", "shell"]),
    ("zsh", &["shell"]),
    ("fish", &["shell"]),
    ("ps1", &["powershell"]),
    ("psm1", &["powershell"]),
    ("psd1", &["powershell"]),
    ("bend", &["bend"]),
    ("nix", &["nix"]),
    ("c", &["c"]),
    ("h", &["c"]),
    ("cpp", &["cpp"]),
    ("cc", &["cpp"]),
    ("cxx", &["cpp"]),
    ("hpp", &["cpp"]),
    ("cs", &["csharp"]),
    ("java", &["java"]),
    ("lua", &["lua"]),
    ("rb", &["ruby"]),
    ("zig", &["zig"]),
    ("kt", &[]),
];

const LIVE_BRACE_GLOB: &str = "**/*.{ts,tsx,mts,cts,js,jsx,mjs,cjs,py,rs,go,java,kt,kts,scala,cs,rb,php,swift,ex,exs,dart,zig,lua,c,cc,cpp,cxx,h,hpp}";

fn spec(value: Value) -> TriggerSpec {
    serde_json::from_value(value).unwrap()
}

fn scoped(scopes: Value) -> TriggerSpec {
    spec(json!({"condition": ["danger"], "trigger_scope": scopes}))
}

fn path_scope(tool: &str, glob: &str) -> Value {
    json!({"named_tool_path": {"tool": tool, "glob": glob}})
}

fn hits(matcher: &CompiledTrigger<'_>, name: &str, path: Option<&str>) -> bool {
    let surface = Surface::Tool {
        name,
        path,
        text: "danger",
    };
    matches!(matcher.evaluate(surface), Outcome::Hit(_))
}

#[test]
fn each_language_admits_exactly_its_own_extensions() {
    let mut wrong = Vec::new();

    for language in LANGUAGES {
        let spec = spec(json!({"condition": ["danger"], "language_keys": [language]}));
        let matcher = match spec.compile() {
            Ok(matcher) => matcher,
            Err(reason) => {
                wrong.push(format!("{language} does not compile: {reason}"));
                continue;
            }
        };

        for (extension, admitted_by) in EXTENSIONS {
            let expected = admitted_by.contains(&language);
            for path in [
                format!("src/file.{extension}"),
                format!(r"C:\src\FILE.{}", extension.to_uppercase()),
            ] {
                if hits(&matcher, "edit", Some(&path)) != expected {
                    wrong.push(format!("{language} on {path}: expected hit = {expected}"));
                }
            }
        }

        for path in [None, Some("Makefile"), Some("src.rs/Makefile")] {
            if hits(&matcher, "edit", path) {
                wrong.push(format!("{language} admitted {path:?}"));
            }
        }
    }

    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    for ext in ["scss", "less", "vue", "json", "mdx"] {
        let trigger = spec(json!({"condition": ["danger"], "language_keys": [ext]}));
        let matcher = trigger
            .compile()
            .unwrap_or_else(|e| panic!("direct extension key {ext} should compile: {e}"));
        assert!(hits(&matcher, "edit", Some(&format!("src/file.{ext}"))));
        assert!(hits(&matcher, "edit", Some(&format!("src/FILE.{}", ext.to_uppercase()))));
        assert!(!hits(&matcher, "edit", Some("src/file.txt")));
        assert!(!hits(&matcher, "edit", Some("Makefile")));
    }
    assert!(
        spec(json!({"ast_condition": ["danger($A)"], "language_keys": ["scss"]}))
            .compile()
            .is_err(),
        "AST conditions still require a supported Tree-sitter grammar"
    );
}

#[test]
fn ast_conditions_follow_the_languages_that_share_an_extension() {
    const CALL: &str = "danger($A)";
    const ELEMENT: &str = "<Danger />";

    for (languages, pattern, path, text, expected) in [
        (json!([]), CALL, "App.tsx", "danger(x);", true),
        (json!(["tsx"]), CALL, "App.tsx", "danger(x);", true),
        (json!(["tsx"]), CALL, "app.ts", "danger(x);", false),
        (json!(["typescript"]), CALL, "App.tsx", "danger(x);", true),
        (json!(["typescript"]), CALL, "app.mts", "danger(x);", true),
        (json!(["typescript"]), CALL, "app.cts", "danger(x);", true),
        (json!(["javascript"]), CALL, "app.mjs", "danger(x);", true),
        (json!(["javascript"]), CALL, "app.cjs", "danger(x);", true),
        // JSX parses only in the Tsx grammar, so both keys must reach that grammar.
        (
            json!(["tsx"]),
            ELEMENT,
            "App.tsx",
            "const a = <Danger />;",
            true,
        ),
        (
            json!(["typescript"]),
            ELEMENT,
            "App.tsx",
            "const a = <Danger />;",
            true,
        ),
        (json!(["tsx"]), CALL, "App.tsx", "// danger(x);", false),
    ] {
        let case = format!("{pattern} for {languages} on {path}: {text}");
        let spec = spec(json!({"ast_condition": [pattern], "language_keys": languages}));
        let matcher = spec
            .compile()
            .unwrap_or_else(|reason| panic!("{case}: {reason}"));
        let outcome = matcher.evaluate(Surface::Tool {
            name: "edit",
            path: Some(path),
            text,
        });
        let wanted = if expected {
            Outcome::Hit(Match::Ast { pattern })
        } else {
            Outcome::NoMatch
        };
        assert_eq!(outcome, wanted, "{case}");
    }
}

#[test]
fn conditionless_reminders_require_a_specific_contact_and_never_block() {
    let path = path_scope("read", "assets/*.astro");
    let contact = |file| Surface::Tool {
        name: "read",
        path: Some(file),
        text: "",
    };
    for (filter, misses) in [
        (json!({"language_keys":["astro"]}), "assets/view.css"),
        (json!({"trigger_scope":[path]}), "src/view.astro"),
    ] {
        let mut spec = spec(filter);
        assert!(spec.compile().is_err(), "default urgency is block");
        spec.urgency = lessons::triggers::Urgency::Remind;
        let matcher = spec.compile().unwrap();
        let first = matcher.evaluate(contact("assets/view.astro"));
        assert!(matches!(first, Outcome::Hit(Match::Surface { .. })));
        assert_eq!(matcher.evaluate(contact(misses)), Outcome::NoMatch);
    }
    let broad = spec(json!({"trigger_scope": ["tool"], "urgency": "remind"}));
    assert!(broad.compile().is_err());
}

#[test]
fn tool_names_admit_underscores_and_match_exactly() {
    let longest = "a".repeat(64);

    for name in [
        "edit",
        "familiar_dispatch",
        "design_doc_write",
        "a",
        "a-b_c9",
        "a_",
        longest.as_str(),
    ] {
        let named = scoped(json!([{"named_tool": name}]));
        let matcher = named
            .compile()
            .unwrap_or_else(|reason| panic!("{name}: {reason}"));
        assert!(hits(&matcher, name, None), "{name} without a path");
        assert!(hits(&matcher, name, Some("a.md")), "{name} with a path");
        assert!(!hits(&matcher, &format!("{name}x"), None), "{name}x");
        assert_eq!(
            matcher.evaluate(Surface::Prose("danger")),
            Outcome::NoMatch,
            "{name} on prose"
        );

        let scoped_path = scoped(json!([path_scope(name, "**/*.md")]));
        let matcher = scoped_path
            .compile()
            .unwrap_or_else(|reason| panic!("{name} with a glob: {reason}"));
        assert!(hits(&matcher, name, Some("docs/a.md")), "{name} path scope");
    }

    let underscored = scoped(json!([{"named_tool": "familiar_dispatch"}]));
    let matcher = underscored.compile().unwrap();
    assert!(!hits(&matcher, "familiar-dispatch", None));
    assert!(!hits(&matcher, "familiar", None));
}

#[test]
fn invalid_tool_names_are_refused_at_decode() {
    let too_long = "a".repeat(65);

    for name in [
        "",
        " edit",
        "edit ",
        "edit\n",
        "edit\u{a0}",
        "\u{a0}edit",
        "Edit",
        "eDit",
        "edit write",
        "edit\nwrite",
        "../../bad",
        "_edit",
        "-edit",
        "9edit",
        "édit",
        "edité",
        "edit.write",
        "tool:edit",
        "edit(**/*.rs)",
        too_long.as_str(),
    ] {
        for scope in [json!({"named_tool": name}), path_scope(name, "**/*.rs")] {
            let decoded = serde_json::from_value::<TriggerSpec>(
                json!({"condition": ["danger"], "trigger_scope": [&scope]}),
            );
            assert!(decoded.is_err(), "decoded {scope}");
        }
    }
}

#[test]
fn path_globs_admit_only_matching_paths() {
    let cases: [(&str, &[&str], &[&str]); 6] = [
        (
            r"**/\*.rs",
            &["*.rs", "/repo/src/*.rs", r"C:\repo\src\*.rs"],
            &["a.rs", "/repo/src/a.rs", r"C:\repo\src\a.rs"],
        ),
        (
            "**/*.wgsl",
            &[
                "a.wgsl",
                "src/a.wgsl",
                "/repo/src/gpu/a.wgsl",
                r"C:\repo\src\a.wgsl",
                r"C:\repo/src\a.wgsl",
            ],
            &["", "wgsl", "a.wgsl.bak", "a.wgslx", "/repo/a.wgsl/b.rs"],
        ),
        (
            "**/*.{ts,tsx,wgsl}",
            &["a.ts", "src/App.tsx", "/repo/a.wgsl", r"C:\repo\App.tsx"],
            &["a.js", "a.tsxx", "a.{ts,tsx,wgsl}", "ts"],
        ),
        (
            "**/src/**/*.js",
            &[
                "src/a.js",
                "/repo/src/a.js",
                "/repo/src/deep/er/a.js",
                r"C:\repo\src\deep\a.js",
            ],
            &[
                "a.js",
                "/repo/lib/a.js",
                "/repo/mysrc/a.js",
                "/repo/src/a.ts",
                r"C:\repo\lib\a.js",
            ],
        ),
        (
            "**/src/**/*_wgsl.js",
            &["/repo/src/gpu/blur_wgsl.js", r"C:\repo\src\blur_wgsl.js"],
            &[
                "/repo/src/gpu/blur.js",
                "/repo/lib/blur_wgsl.js",
                "/repo/src/blur_wgsl.ts",
            ],
        ),
        (
            "**/docs/**/*.md",
            &["docs/a.md", r"D:\repo\docs\guide\a.md"],
            &["README.md", "/repo/docs/a.txt"],
        ),
    ];

    for (glob, admitted, refused) in cases {
        let spec = scoped(json!([path_scope("edit", glob)]));
        let matcher = spec
            .compile()
            .unwrap_or_else(|reason| panic!("{glob}: {reason}"));

        for path in admitted {
            assert!(
                hits(&matcher, "edit", Some(path)),
                "{glob} refused {path:?}"
            );
            assert!(
                !hits(&matcher, "write", Some(path)),
                "{glob} for edit fired on write {path:?}"
            );
        }
        for path in refused {
            assert!(
                !hits(&matcher, "edit", Some(path)),
                "{glob} admitted {path:?}"
            );
        }
        assert!(!hits(&matcher, "edit", None), "{glob} without a path");
        assert_eq!(matcher.evaluate(Surface::Prose("danger")), Outcome::NoMatch);
    }
}

#[test]
fn the_live_brace_glob_admits_every_listed_extension() {
    let spec = scoped(json!([path_scope("edit", LIVE_BRACE_GLOB)]));
    let matcher = spec.compile().unwrap();

    for extension in [
        "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "py", "rs", "go", "java", "kt",
        "kts", "scala", "cs", "rb", "php", "swift", "ex", "exs", "dart", "zig", "lua", "c", "cc",
        "cpp", "cxx", "h", "hpp",
    ] {
        for path in [
            format!("/repo/src/file.{extension}"),
            format!(r"C:\repo\src\file.{extension}"),
        ] {
            assert!(hits(&matcher, "edit", Some(&path)), "refused {path}");
        }
    }
    for path in ["a.md", "a.json", "a.css", "a.cppx", "a.r", "src/rs"] {
        assert!(!hits(&matcher, "edit", Some(path)), "admitted {path}");
    }
}

#[test]
fn a_path_scope_never_matches_a_missing_path() {
    for glob in ["**", "*", "**/*"] {
        let spec = scoped(json!([path_scope("edit", glob)]));
        let matcher = spec.compile().unwrap();
        assert!(hits(&matcher, "edit", Some("a.rs")), "{glob} on a.rs");
        assert!(!hits(&matcher, "edit", None), "{glob} without a path");
    }
}

#[test]
fn invalid_globs_are_refused_at_compile() {
    for glob in [
        "**/*.{ts,tsx",
        "**/*.ts}",
        "**/[",
        "**/[z-a].rs",
        "**/*.rs\\",
    ] {
        let bad = path_scope("edit", glob);
        assert!(
            scoped(json!([bad])).compile().is_err(),
            "accepted glob {glob:?}"
        );
        assert!(
            scoped(json!([path_scope("edit", "**/*.rs"), bad]))
                .compile()
                .is_err(),
            "accepted glob {glob:?} behind a valid one"
        );
    }
}

#[test]
fn mixed_scopes_keep_each_glob_with_its_own_tool() {
    let mixed = scoped(json!([
        "text",
        path_scope("edit", "**/*.wgsl"),
        {"named_tool": "familiar_dispatch"},
        path_scope("write", "**/docs/**/*.md"),
        path_scope("edit", "**/*.nix"),
    ]));
    let matcher = mixed.compile().unwrap();

    for (tool, path, expected) in [
        ("edit", Some("a.wgsl"), true),
        ("edit", Some("a.nix"), true),
        ("edit", Some("docs/a.md"), false),
        ("write", Some("docs/a.md"), true),
        ("write", Some("a.wgsl"), false),
        ("write", Some("a.nix"), false),
        ("familiar_dispatch", None, true),
        ("familiar_dispatch", Some("a.txt"), true),
        ("read", Some("a.wgsl"), false),
    ] {
        assert_eq!(
            hits(&matcher, tool, path),
            expected,
            "{tool} on {path:?} should hit = {expected}"
        );
    }
    assert!(matches!(
        matcher.evaluate(Surface::Prose("danger")),
        Outcome::Hit(_)
    ));

    let narrowed = spec(json!({
        "condition": ["danger"],
        "trigger_scope": [path_scope("edit", "**/src/**")],
        "language_keys": ["wgsl"],
    }));
    let matcher = narrowed.compile().unwrap();
    assert!(hits(&matcher, "edit", Some("src/a.wgsl")));
    assert!(
        !hits(&matcher, "edit", Some("src/a.glsl")),
        "wrong language"
    );
    assert!(!hits(&matcher, "edit", Some("lib/a.wgsl")), "wrong path");
}

#[sqlx::test(migrations = false)]
async fn stored_path_scopes_fire_and_refused_ones_leave_the_trigger_intact(
    pool: PgPool,
) -> Result<(), lessons::Error> {
    sqlx::raw_sql(include_str!("../../../substrate/schema_v1.sql"))
        .execute(&pool)
        .await?;
    lessons::install(&pool).await?;
    sqlx::raw_sql(
        "INSERT INTO operators(operator_key,display_name) VALUES ('op','Operator');
         INSERT INTO spirits(room,spirit_name,operator_key) VALUES ('alpha','Alpha','op')",
    )
    .execute(&pool)
    .await?;

    let alpha = RoomKey::parse("alpha").unwrap();
    let scope = CommonsOrRoomKey::Room(alpha.clone());
    let lesson = serde_json::from_value(
        json!({"family": "coding", "slug": "scoped", "title": "Lesson", "body": "Body"}),
    )
    .unwrap();
    let id = PositiveId::parse(store::write(&pool, &scope, &lesson).await?.id).unwrap();

    let scopes = json!([
        path_scope("edit", LIVE_BRACE_GLOB),
        path_scope("edit", "**/*.wgsl"),
        {"named_tool": "familiar_dispatch"},
    ]);
    let armed = scoped(scopes.clone());
    store::set_trigger(&pool, &scope, id, Some(&armed))
        .await?
        .unwrap();

    // Invalid tool names cannot reach the store: they never decode.
    for glob in ["**/[", r"**/*.rs\"] {
        let refused = scoped(json!([path_scope("edit", glob)]));
        let result = store::set_trigger(&pool, &scope, id, Some(&refused)).await;
        assert!(
            matches!(result, Err(lessons::Error::InvalidInput(_))),
            "stored {glob:?}"
        );
    }

    let stored: Value = sqlx::query_scalar(
        "SELECT trigger_spec #> '{trigger,trigger_scope}' FROM lessons WHERE id = $1",
    )
    .bind(id.get())
    .fetch_one(&pool)
    .await?;
    assert_eq!(stored, scopes);
    let read = store::get(&pool, &scope, id).await?.unwrap();
    assert_eq!(read.trigger_spec.unwrap().trigger, Some(armed));

    let edit = |path| Surface::Tool {
        name: "edit",
        path,
        text: "danger",
    };
    let missed = [
        edit(None),
        edit(Some("docs/a.md")),
        Surface::Prose("danger"),
    ];
    let quiet = lessons::firing::match_and_record(&pool, &alpha, "s", None, None, &missed).await?;
    assert!(quiet.fired.is_empty(), "{:?}", quiet.fired);

    let surfaces = [edit(Some("docs/a.md")), edit(Some(r"C:\repo\src\a.wgsl"))];
    let loud = lessons::firing::match_and_record(&pool, &alpha, "s", None, None, &surfaces).await?;
    assert_eq!(
        loud.fired
            .iter()
            .map(|fire| (fire.lesson.id, fire.surface_index))
            .collect::<Vec<_>>(),
        [(id.get(), 1)]
    );
    Ok(())
}

#[test]
fn bash_tool_infers_shell_and_bash_language_keys() {
    use hearth_ids::Slug;
    use lessons::triggers::{Outcome, Surface, TriggerScope, TriggerSpec};

    for keys in [vec!["bash", "shell"], vec!["shell"]] {
        let spec = TriggerSpec {
            condition: vec![r"pkill\s+-f".into()],
            language_keys: keys.into_iter().map(|k| Slug::parse(k).unwrap()).collect(),
            trigger_scope: vec![TriggerScope::NamedTool(
                serde_json::from_str("\"bash\"").unwrap(),
            )],
            ..Default::default()
        };
        let compiled = spec.compile().unwrap();
        let outcome = compiled.evaluate(Surface::Tool {
            name: "bash",
            path: Some("/tmp/repo/"),
            text: "pkill -f athanor-host",
        });
        assert!(
            matches!(outcome, Outcome::Hit(_)),
            "expected bash trigger hit, got {outcome:?}"
        );
    }
}
