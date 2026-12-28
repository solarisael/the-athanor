use structural_check::{Finding, Limits, check, regressions};

fn inspect(path: &str, text: &str) -> Vec<Finding> {
    check(path, text, Limits::default())
}

fn rust(name: &str, count: usize) -> String {
    format!(
        "fn {name}() {{ {} }}\n",
        "if condition { run(); } ".repeat(count)
    )
}

fn single(path: &str, text: &str) -> Finding {
    let mut found = inspect(path, text);
    assert_eq!(found.len(), 1, "{path}: {found:?}");
    found.remove(0)
}

#[test]
fn default_line_limits_are_inclusive() {
    let function = |n| format!("fn save() {{\n{}}}", "\n".repeat(n));
    assert!(inspect("save.rs", &function(58)).is_empty());
    let issue = single("save.rs", &function(59));
    assert!(issue.retry && issue.message.contains("61 lines (limit 60)"));

    let file = |n| "// note\n".repeat(n);
    assert!(inspect("save.rs", &file(500)).is_empty());
    let issue = single("save.rs", &file(501));
    assert!(issue.retry && issue.message.contains("501 lines (limit 500)"));
}

#[test]
fn exact_boundaries_separate_nudges_from_retries() {
    assert!(inspect("handler.rs", &rust("dispatch", 10)).is_empty());

    for count in [11, 15, 16] {
        let issue = single("handler.rs", &rust("dispatch", count));
        assert_eq!(issue.retry, count > 15);
        assert!(issue.message.contains(&format!("{count} decision points")));
        assert!(issue.message.contains("limit 15"), "{issue:?}");
    }

    let file = rust("consume", 10).repeat(6);
    assert!(inspect("batch.rs", &file).is_empty());
    let issue = single("batch.rs", &format!("{file}{}", rust("flush", 1)));
    assert!(issue.retry);
    assert!(issue.message.contains("module lines 1-7"));
    assert!(issue.message.contains("61 decision points"));
    assert!(issue.message.contains("limit 60"));
}

#[test]
fn rust_matches_house_rules_including_let_else_guard_and_zero_arg_closure() {
    // scripts/decision-points.mjs: conditional 3, letElse 1, loop 3,
    // logical 3, matchesMacro 1, matchArms 2.
    let source = r#"impl Worker for Processor {
    fn eval() {
        let Some(x) = load() else { return };
        if ready && ok || done {}
        loop { break; }
        while ok {}
        for _ in 0..3 {}
        match x { 1 if ready => go(), 2 => stop(), _ => idle(), }
        let y = if a { 1 } else { 2 };
        let _ = matches!(x, 1 | 2);
        let _ = || {};
        /* match x { if => } */ log!("if else for while loop && || ::matches!");
    }
}"#;
    let issue = inspect("runner.rs", source)
        .into_iter()
        .find(|f| f.message.contains("decision points"))
        .unwrap();
    assert!(
        issue
            .message
            .contains("Processor::eval lines 2-13: 13 decision points"),
        "{issue:?}"
    );
    assert!(!issue.retry);
}

#[test]
fn logical_operators_count_but_text_types_and_optional_chaining_do_not() {
    let expression = "(a && b || c) ?? d; ".repeat(5);
    for ext in ["js", "mjs", "cjs", "jsx", "ts", "tsx", "cts", "mts"] {
        let source = format!(
            "const fold = (a, b, c, d) => {{\n// if && ||\n'if for'; obj?.field; {expression}return ok ? 1 : 0;\n}};"
        );
        let issue = single(&format!("input.{ext}"), &source);
        assert!(issue.retry);
        assert!(
            issue
                .message
                .contains("fn fold lines 1-4: 16 decision points"),
            "{issue:?}"
        );
    }

    let source = format!(
        "class Picker {{ show(x?: string) {{ {} return <p>if x</p>; }} }}",
        "if (x) render(); ".repeat(10)
    );
    assert!(inspect("picker.tsx", &source).is_empty());
}

#[test]
fn python_counts_real_decisions_and_isolates_nested_functions() {
    let source = format!(
        "class Runner:\n    def run(self):\n        if ready: start()\n        def work():\n{}            return True if ok else False\n        work()\n",
        "            if x and y or z: act()\n".repeat(5)
    );
    let issue = inspect("batch.py", &source)
        .into_iter()
        .find(|f| f.message.contains("decision points"))
        .unwrap();
    assert!(issue.retry);
    assert!(
        issue
            .message
            .contains("fn Runner::run::work lines 4-10: 16 decision points"),
        "{issue:?}"
    );
}

#[test]
fn limits_use_inclusive_source_lines_and_do_not_charge_nested_js_bodies_twice() {
    let source =
        "function install() {\r\n  function run() {\r\n    read();\r\n    act();\r\n  }\r\n}\r\n";
    let limits = Limits {
        function_lines: 3,
        file_lines: 5,
    };
    let issues = check("entry.js", source, limits);
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert!(issues.iter().all(|f| f.retry));
    for (symbol, span, count, limit) in [("install::run", "2-5", 4, 3), ("module", "1-6", 6, 5)] {
        let issue = issues.iter().find(|f| f.message.contains(symbol)).unwrap();
        assert!(issue.message.contains(&format!("lines {span}")));
        assert!(issue.message.contains(&format!("{count} lines")));
        assert!(issue.message.contains(&format!("limit {limit}")));
    }
    assert!(
        check(
            "entry.js",
            source,
            Limits {
                function_lines: 4,
                file_lines: 6
            }
        )
        .is_empty()
    );
}

#[test]
fn interior_runs_need_space_across_phases_or_after_three_statements() {
    for (path, start, guard, action, end) in [
        (
            "api.rs",
            "fn save() {\n    let x = load();",
            "    if !ok { return; }",
            "    save(x);\n",
            "}",
        ),
        (
            "api.ts",
            "function save() {\n    const x = load();",
            "    if (!ok) return;",
            "    save(x);\n",
            "}",
        ),
        (
            "api.py",
            "def save():\n    x = load()",
            "    if not ok: return",
            "    save(x)\n",
            "",
        ),
    ] {
        let actions = action.repeat(2);
        let wall = format!("{start}\n{guard}\n{actions}{end}");
        let issue = single(path, &wall);
        assert!(
            issue.retry
                && issue.message.contains("0 blank lines")
                && issue.message.contains("#200")
        );
        assert!(inspect(path, &format!("{start}\n   \n{guard}\n{actions}{end}")).is_empty());
        assert!(
            single(path, &format!("{start}\n\n{actions}{actions}{action}{end}"))
                .message
                .contains("5 lines with 0 blank lines")
        );
        assert!(inspect(path, &format!("{start}\n{guard}\n{action}{end}")).is_empty());
    }
}

#[test]
fn independent_runs_keep_their_own_baselines() {
    let long = "save();\n".repeat(7);
    let before = format!("fn f() {{\na();\nb();\nc();\nd();\n\n{long}}}");
    let after = before.replace("b();", "b();\n");
    assert!(regressions("api.rs", &before, &after, Limits::default()).is_empty());
    let two = "fn f() {\na();\nb();\nc();\nd();\n\nx();\ny();\nz();\nw();\n}";
    assert_eq!(inspect("api.rs", two).len(), 2);
    let switch = "function f() {\nconst x = read();\nswitch (x) {\ncase 1: break;\n}\n}";
    assert!(single("api.ts", switch).message.contains("#200"));
    let python = "def f():\n    assert valid(\n        value\n    )\n    return value";
    assert!(single("api.py", python).message.contains("#200"));
}

#[test]
fn one_multiline_statement_is_not_a_wall() {
    for body in ["Ok(Foo {\n a,\n b,\n})", "sqlx::query(\n sql,\n)\n.await?;"] {
        assert!(inspect("api.rs", &format!("fn save() {{\n{body}\n}}")).is_empty());
    }
}

#[test]
fn a_guard_and_a_read_or_exit_are_distinct_phases() {
    for body in [
        "let a = load();\nensure!(\n a.valid()\n);",
        "let a = load();\nlet Some(b) = a else {\n return;\n};",
        "assert_eq!(a, b);\nOk(Foo {\n a,\n})",
        "match a {\n _ => (),\n}\nreturn;",
    ] {
        let issue = single("api.rs", &format!("fn save() {{\n{body}\n}}"));
        assert!(
            issue.retry && issue.message.contains("4 lines with 0 blank lines"),
            "{issue:?}"
        );
    }
}

#[test]
fn flag_clusters_need_writes_to_distinct_flags_in_distinct_branches() {
    for (path, text) in [
        (
            "task.rs",
            "fn advance() { if start { self.running = true; } else { self.done = true; } }",
        ),
        (
            "task.js",
            "function advance() { if (start) job.status = 'active'; else job.phase = 'finished'; }",
        ),
        (
            "task.py",
            "def advance():\n    if start: job.running = True\n    else: job.done = True",
        ),
    ] {
        let issue = single(path, text);
        assert!(
            issue.retry
                && issue.message.contains("2 state flags")
                && issue.message.contains("#687")
                && issue.message.contains("#114")
        );
    }

    let same_case = "function f(x) { switch(x) { case 1: a = true; b = false; break; } }";
    assert!(inspect("task.js", same_case).is_empty());

    for clean in [
        "if x { ready = true; done = false; }",
        "if x { state = State::Active; } else { state = State::Done; }",
        "if x { ready = true; } else { ready = false; }",
        "if x { name = \"active\"; } else { description = \"done\"; }",
        "if x { let ready = true; } else { let done = false; }",
    ] {
        assert!(inspect("task.rs", &format!("fn advance() {{ {clean} }}")).is_empty());
    }
}

#[test]
fn skips_generated_vendor_fixture_and_test_sources_and_unknown_formats() {
    let limits = Limits {
        function_lines: 0,
        file_lines: 0,
    };
    for path in [
        "NOTES.md",
        "Cargo.lock",
        "data.json",
        "generated/mod.rs",
        "vendor/module.py",
        "app.min.js",
        "node_modules/lib/mod.ts",
        "client.generated.ts",
        "src/types.d.ts",
        "tests/api.rs",
        "api.spec.ts",
        "tests.rs",
        "test_client.py",
        "api_test.py",
        r"src\__fixtures__\output.tsx",
    ] {
        assert!(check(path, "production()", limits).is_empty(), "{path}");
    }

    assert!(
        check(
            "client.ts",
            "// Code generated by protoc. DO NOT EDIT.\nfn();",
            limits
        )
        .is_empty()
    );
    assert!(check("model.py", "# @generated\nx = 42", limits).is_empty());
    assert!(!check("contest.rs", "fn generate() {}", limits).is_empty());
    assert!(!check("render_d.rs", "fn render() {}", limits).is_empty());
}

#[test]
fn rust_test_items_are_excluded_without_shifting_production_coordinates() {
    let heavy = rust("scenario", 70);
    let source = format!(
        "#[cfg(test)]\nmod specs {{\n{heavy}}}\n#[tokio::test]\n#[ignore]\n{heavy}#[cfg(not(test))]\n{}",
        rust("dispatch", 16)
    );
    let issues = check(
        "lib.rs",
        &source,
        Limits {
            function_lines: 1,
            file_lines: 2,
        },
    );
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(
        issues[0]
            .message
            .contains("fn dispatch lines 9-9: 16 decision points")
    );
}

#[test]
fn regressions_only_suppress_same_symbol_same_rule_nonworsening_debt_once() {
    let before = rust("dispatch", 17);
    let run = |source: &str| regressions("host.rs", &before, source, Limits::default());
    assert!(run(&format!("\n\n{before}")).is_empty());
    assert!(run(&rust("dispatch", 16)).is_empty());
    assert!(run(&rust("dispatch", 18))[0].retry);
    assert!(run(&rust("record", 16))[0].retry);
    assert!(run(&rust("dispatch", 15)).is_empty());
    assert_eq!(run(&before.repeat(2)).len(), 1);
    assert!(run("fn dispatch() { if x { a = true; } else { b = true; } }")[0].retry);

    let decisions = "if (ok) save(); ".repeat(16);
    let before = format!("function load() {{ {decisions} }}");
    let after = format!("function load() {{ app.on('save', () => {{ {decisions} }}); }}");
    let issues = regressions("task.js", &before, &after, Limits::default());
    assert_eq!(issues.len(), 1);
    assert!(
        issues[0]
            .message
            .contains("fn load::app.on lines 1-1: 16 decision points")
    );
}
