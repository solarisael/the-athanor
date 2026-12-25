//! Open-ended JSON is refused while the envelope decodes, before any dispatcher sees it.
use protocol::{ClientEnvelope, commands::library::DesignValue};
use serde::de::{
    Deserialize, DeserializeSeed, IntoDeserializer, MapAccess,
    value::{F64Deserializer, MapAccessDeserializer, SeqDeserializer},
};
use serde_json::{Map, Value, json};
use std::cell::Cell;

const DUPLICATE: &str = "duplicate json key";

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

/// Decodes `raw` exactly as spelled through all six open-ended doors.
/// `serde_json::Value` cannot build these fixtures: it would erase a repeated key.
/// An accepted object comes back as read from the wire the decoder re-emits.
fn decode_everywhere(raw: &str) -> Vec<(&'static str, Result<Value, String>)> {
    let [evidence, inputs, report] = text_doors(raw);
    let spelled = |field| design(field, &json!("@raw")).replace(r#""@raw""#, raw);

    let mut outcomes: Vec<_> = [
        ("evidence", evidence, "/command/scorecard/evidence"),
        ("inputsSchema", inputs, "/command/definition/inputsSchema"),
        ("reportSchema", report, "/command/definition/reportSchema"),
        ("values", spelled("values"), "/command/values"),
        ("provenance", spelled("provenance"), "/command/provenance"),
    ]
    .into_iter()
    .map(|(door, frame, pointer)| {
        let outcome = serde_json::from_str::<ClientEnvelope>(&frame)
            .map(|decoded| emitted_object(&decoded, pointer))
            .map_err(|error| error.to_string());
        (door, outcome)
    })
    .collect();

    let standalone = serde_json::from_str::<DesignValue>(raw)
        .map(|decoded| serde_json::to_value(decoded).unwrap())
        .map_err(|error| error.to_string());
    outcomes.push(("standalone", standalone));
    outcomes
}

fn emitted_object(envelope: &ClientEnvelope, pointer: &str) -> Value {
    let wire = serde_json::to_value(envelope).unwrap();
    let field = wire.pointer(pointer).unwrap();

    match field.as_str() {
        Some(text) => serde_json::from_str(text).unwrap(),
        None => field.clone(),
    }
}

fn assert_refused_everywhere(raw: &str, reason: &str) {
    let shown: String = raw.chars().take(80).collect();
    for (door, outcome) in decode_everywhere(raw) {
        match outcome {
            Ok(_) => panic!("{door} accepted {shown}"),
            Err(error) => assert!(error.contains(reason), "{door} {shown}: {error}"),
        }
    }
}

#[test]
fn repeated_keys_are_refused_at_every_level_and_in_every_spelling() {
    for raw in [
        r#"{"a":1,"a":2}"#,
        r#"{"a":1,"a":1}"#,
        r#"{"a":null,"a":1}"#,
        r#"{"a":1,"b":2,"a":3}"#,
        r#"{"o":{"a":1,"a":2}}"#,
        r#"{"o":[0,{"p":{"a":1,"a":2}}]}"#,
        // Keys are compared after unescaping, not as spelled.
        r#"{"a":1,"\u0061":2}"#,
        r#"{"\u0061":1,"a":2}"#,
        r#"{"/":1,"\/":2}"#,
        r#"{"é":1,"\u00E9":2}"#,
        r#"{"😀":1,"\ud83d\ude00":2}"#,
        r#"{"o":[{"a":1,"\u0061":2}]}"#,
    ] {
        assert_refused_everywhere(raw, DUPLICATE);
    }
}

#[test]
fn a_repeated_key_cannot_shadow_a_value_beyond_the_limits() {
    let long_key = "k".repeat(129);
    for (bomb, reason) in [
        (json!("x".repeat(4097)).to_string(), "exceeds 4096 bytes"),
        (json!("x".repeat(50_000)).to_string(), "exceeds 4096 bytes"),
        (json!(vec![0; 5_000]).to_string(), "more than 64 entries"),
        (
            format!("{}0{}", "[".repeat(21), "]".repeat(21)),
            "deeper than 8",
        ),
        (keyed("k".repeat(200)).to_string(), "1 to 128 bytes"),
        // The outer array is depth 1 under the root, so the leaf is depth 9.
        (
            format!("{}0{}", "[".repeat(8), "]".repeat(8)),
            "deeper than 8",
        ),
        (json!(vec![0; 65]).to_string(), "more than 64 entries"),
        (wide_object(65).to_string(), "more than 64 entries"),
        (nodes(256).to_string(), "more than 256 values"),
        (r#"{"":1}"#.to_owned(), "1 to 128 bytes"),
        (format!(r#"{{"{long_key}":1}}"#), "1 to 128 bytes"),
    ] {
        // Shadowed: the bomb is refused on its own account before the second key arrives.
        assert_refused_everywhere(&format!(r#"{{"a":{bomb},"a":1}}"#), reason);
        // Shadowing: the repeated key is refused before the bomb is read.
        assert_refused_everywhere(&format!(r#"{{"a":1,"a":{bomb}}}"#), DUPLICATE);
        assert_refused_everywhere(&format!(r#"{{"a":1,"\u0061":{bomb}}}"#), DUPLICATE);
    }
}

#[test]
fn distinct_objects_may_use_the_same_key_and_keep_every_value() {
    for raw in [
        r#"{"a":{"a":1,"b":{"a":2}},"b":{"a":3},"c":[{"a":4},{"a":5},{"\u0061":6}]}"#,
        // Similar keys that are not equal once unescaped.
        r#"{"a":1,"A":2,"a ":3,"\\u0061":4,"é":5,"e\u0301":6}"#,
        r#"{"k":[null,true,false,-9223372036854775808,18446744073709551615,-1.5,"",{},[]]}"#,
    ] {
        let expected: Value = serde_json::from_str(raw).unwrap();
        for (door, outcome) in decode_everywhere(raw) {
            assert_eq!(outcome.as_ref(), Ok(&expected), "{door} {raw}");
        }
    }
}

#[test]
fn a_refused_key_wins_over_the_malformed_value_behind_it() {
    let long_key = "k".repeat(129);
    for (raw, reason) in [
        (r#"{"a":1,"a":!}"#.to_owned(), DUPLICATE),
        (r#"{"a":1,"\u0061":!}"#.to_owned(), DUPLICATE),
        (r#"{"o":[{"a":1,"a":!}]}"#.to_owned(), DUPLICATE),
        (r#"{"":!}"#.to_owned(), "1 to 128 bytes"),
        (format!(r#"{{"{long_key}":!}}"#), "1 to 128 bytes"),
    ] {
        for frame in text_doors(&raw) {
            let error = serde_json::from_str::<ClientEnvelope>(&frame).unwrap_err();
            assert!(error.to_string().contains(reason), "{raw}: {error}");
        }

        let error = serde_json::from_str::<DesignValue>(&raw).unwrap_err();
        assert!(error.to_string().contains(reason), "{raw}: {error}");
    }
}

/// A map source that records how many values the decoder asked for.
struct CountedMap<'a> {
    keys: std::slice::Iter<'a, String>,
    values_read: &'a Cell<usize>,
}

impl<'de> MapAccess<'de> for CountedMap<'_> {
    type Error = serde_json::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        self.keys
            .next()
            .map(|key| seed.deserialize(key.as_str().into_deserializer()))
            .transpose()
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        self.values_read.set(self.values_read.get() + 1);
        seed.deserialize(0_u64.into_deserializer())
    }
}

/// Values read, and the refusal, for a standalone value and for a design write's field.
/// The envelope buffers a design write before its fields decode, so malformed text
/// cannot show the order there. Counting reads can.
fn counted_refusals(keys: &[String]) -> [(usize, String); 2] {
    let (standalone_reads, field_reads) = (Cell::new(0), Cell::new(0));
    let source = |values_read| {
        MapAccessDeserializer::new(CountedMap {
            keys: keys.iter(),
            values_read,
        })
    };

    let standalone = DesignValue::deserialize(source(&standalone_reads)).unwrap_err();
    let field = protocol_json::bounded_fields(source(&field_reads)).unwrap_err();

    [
        (standalone_reads.get(), standalone.to_string()),
        (field_reads.get(), field.to_string()),
    ]
}

#[test]
fn a_refused_key_stops_the_decoder_before_its_value_is_read() {
    for (refused, reason) in [
        ("a".to_owned(), DUPLICATE),
        (String::new(), "1 to 128 bytes"),
        ("k".repeat(129), "1 to 128 bytes"),
    ] {
        let keys = ["a".to_owned(), "b".to_owned(), refused, "c".to_owned()];
        for (values_read, error) in counted_refusals(&keys) {
            assert!(error.contains(reason), "{error}");
            assert_eq!(values_read, 2, "{error}");
        }
    }
}

#[test]
fn oversized_input_is_abandoned_at_the_limit_instead_of_drained() {
    let keys: Vec<_> = (0..1_000).map(|n| format!("k{n}")).collect();
    for (values_read, error) in counted_refusals(&keys) {
        assert!(error.contains("more than 64 entries"), "{error}");
        assert_eq!(values_read, 64);
    }

    let pulled = Cell::new(0);
    let items = (0..1_000_u64).inspect(|_| pulled.set(pulled.get() + 1));
    let source = SeqDeserializer::<_, serde_json::Error>::new(items);
    let error = DesignValue::deserialize(source).unwrap_err().to_string();
    assert!(error.contains("more than 64 entries"), "{error}");
    assert!(pulled.get() <= 65, "pulled {} items", pulled.get());

    // Each row is 61 values: the fifth row crosses 256 while every array stays legal.
    let pulled = Cell::new(0);
    let rows = (0..64)
        .inspect(|_| pulled.set(pulled.get() + 1))
        .map(|_| vec![0_u64; 60]);
    let source = SeqDeserializer::<_, serde_json::Error>::new(rows);
    let error = DesignValue::deserialize(source).unwrap_err().to_string();
    assert!(error.contains("more than 256 values"), "{error}");
    assert!(pulled.get() <= 5, "pulled {} rows", pulled.get());
}

/// JSON text cannot spell these, but another serde source can hand them over.
#[test]
fn numbers_that_are_not_finite_are_refused() {
    for number in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let source: F64Deserializer<serde_json::Error> = number.into_deserializer();
        assert!(DesignValue::deserialize(source).is_err(), "{number}");
    }
}
