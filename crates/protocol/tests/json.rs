//! Open-ended JSON is refused while the envelope decodes, before any dispatcher sees it.
use protocol::{ClientEnvelope, commands::library::DesignValue};
use serde_json::{Map, Value, json};

const DEFINITION: &str = r#"{"id":"survey","version":"1.0.0","class":"map-reduce","purpose":"Survey","roles":{},"proofCheckers":[],"bounceCap":2}"#;

fn envelope(command: Value) -> String {
    json!({
        "meta": {"request_id": "550e8400-e29b-41d4-a716-446655440000", "room": "north"},
        "command": command,
    })
    .to_string()
}

fn eval(evidence: &str) -> String {
    envelope(json!({
        "type": "magic", "action": "spell_eval_record",
        "eval_id": "550e8400-e29b-41d4-a716-446655440001",
        "spell_id": "survey", "git_sha": "abc1234",
        "scorecard": {
            "fidelityOk": true, "coverageOk": true, "fallbackOk": true, "trials": 3, "minTrials": 3,
            "recallBps": 9000, "baseRecallBps": 8000, "fpBps": 5, "baseFpBps": 5, "evidence": evidence,
        },
    }))
}

fn spell(field: &str, schema: &str) -> String {
    let mut definition: Value = serde_json::from_str(DEFINITION).unwrap();
    definition[field] = json!(schema);
    envelope(json!({
        "type": "magic", "action": "spell_upsert", "enabled": true, "definition": definition,
    }))
}

fn design(field: &str, object: &Value) -> String {
    let mut command = json!({
        "type": "library", "action": "design_doc_write",
        "system": "harbor", "doc_type": "token", "name": "Lantern",
    });
    command[field] = object.clone();
    envelope(command)
}

fn text_doors(text: &str) -> [String; 3] {
    [
        eval(text),
        spell("inputsSchema", text),
        spell("reportSchema", text),
    ]
}

/// Every wire field that carries an open-ended object, as text or as the object itself.
fn doors(object: &Value) -> Vec<String> {
    let mut frames = text_doors(&object.to_string()).to_vec();
    frames.extend([design("values", object), design("provenance", object)]);
    frames
}

fn assert_accepted(object: &Value) {
    for frame in doors(object) {
        let decoded: ClientEnvelope = serde_json::from_str(&frame).unwrap();
        let wire = serde_json::to_string(&decoded).unwrap();
        assert_eq!(
            serde_json::from_str::<ClientEnvelope>(&wire).unwrap(),
            decoded
        );
    }
}

fn assert_refused(object: &Value, reason: &str) {
    for frame in doors(object) {
        let error = serde_json::from_str::<ClientEnvelope>(&frame).unwrap_err();
        assert!(error.to_string().contains(reason), "{error}");
    }
}

/// A leaf at exactly `depth`, alternating objects and arrays under the root object.
fn leaf_at(depth: usize) -> Value {
    let inner = (1..depth).fold(json!(0), |node, level| {
        if level % 2 == 0 {
            json!({ "k": node })
        } else {
            json!([node])
        }
    });
    json!({ "k": inner })
}

/// `total` values: the root, four arrays, and leaves.
fn nodes(total: usize) -> Value {
    let leaves = total - 5;
    let array = |index: usize| vec![0; leaves / 4 + usize::from(index < leaves % 4)];
    json!({"a": array(0), "b": array(1), "c": array(2), "d": array(3)})
}

fn wide_object(entries: usize) -> Value {
    let object: Map<_, _> = (0..entries).map(|n| (format!("k{n}"), json!(n))).collect();
    Value::Object(object)
}

fn keyed(key: String) -> Value {
    Value::Object(Map::from_iter([(key, json!(1))]))
}

#[test]
fn text_that_is_not_one_json_object_is_refused() {
    for text in [
        "note",
        "[1]",
        "null",
        "7",
        r#""{}""#,
        "",
        "  ",
        "{",
        "{} {}",
        r#"{"a":NaN}"#,
        r#"{"a":1e999}"#,
    ] {
        for frame in text_doors(text) {
            assert!(
                serde_json::from_str::<ClientEnvelope>(&frame).is_err(),
                "{text}"
            );
        }
    }
}

#[test]
fn design_fields_that_are_not_objects_are_refused() {
    for value in [json!(null), json!([1]), json!("{}"), json!(7)] {
        for field in ["values", "provenance"] {
            let frame = design(field, &value);
            assert!(
                serde_json::from_str::<ClientEnvelope>(&frame).is_err(),
                "{frame}"
            );
        }
    }

    let overflow = design("values", &json!({"a": 7})).replace(r#"{"a":7}"#, r#"{"a":1e999}"#);
    assert!(overflow.contains("1e999"));
    assert!(serde_json::from_str::<ClientEnvelope>(&overflow).is_err());
}

#[test]
fn limits_accept_their_edge_and_refuse_the_next_value() {
    for (edge, beyond, reason) in [
        (leaf_at(8), leaf_at(9), "deeper than 8"),
        (nodes(256), nodes(257), "more than 256 values"),
        (wide_object(64), wide_object(65), "more than 64 entries"),
        (
            json!({"k": vec![0; 64]}),
            json!({"k": vec![0; 65]}),
            "more than 64 entries",
        ),
        // Two bytes per character: the limits count bytes.
        (
            keyed("é".repeat(64)),
            keyed("é".repeat(64) + "k"),
            "1 to 128 bytes",
        ),
        (
            json!({"k": "é".repeat(2048)}),
            json!({"k": "é".repeat(2048) + "k"}),
            "exceeds 4096 bytes",
        ),
    ] {
        assert_accepted(&edge);
        assert_refused(&beyond, reason);
    }

    assert_accepted(&json!({}));
    assert_refused(&keyed(String::new()), "1 to 128 bytes");
    assert_refused(&json!({"k": [{"": 1}]}), "1 to 128 bytes");
}

#[test]
fn hostile_nesting_is_refused_without_exhausting_the_stack() {
    let nested = format!(r#"{{"k":{}{}}}"#, "[".repeat(30_000), "]".repeat(30_000));
    for frame in text_doors(&nested) {
        assert!(serde_json::from_str::<ClientEnvelope>(&frame).is_err());
    }

    let frame = design("values", &json!({"k": 7})).replace(r#"{"k":7}"#, &nested);
    assert!(frame.len() > nested.len());
    assert!(serde_json::from_str::<ClientEnvelope>(&frame).is_err());
}

#[test]
fn standalone_design_values_have_the_same_limits_as_writes() {
    let text = leaf_at(8).to_string();
    let stored: DesignValue = serde_json::from_str(&text).unwrap();
    assert_eq!(serde_json::to_string(&stored).unwrap(), text);
    for invalid in [leaf_at(9), nodes(257), wide_object(65)] {
        assert!(serde_json::from_value::<DesignValue>(invalid).is_err());
    }
}
