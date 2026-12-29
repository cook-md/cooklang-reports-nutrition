//! What each way of writing an ingredient is sent as.
//!
//! `fixtures/ingredient-items.json` is the list: a line of Cooklang and the
//! item it becomes, `null` for a link to another recipe, which is not sent.
//! Other clients of the service test themselves against the same file. After a
//! deliberate change, rewrite it with
//! `UPDATE_FIXTURES=1 cargo test -p cooklang-reports-nutrition --test ingredient_items`.

use std::path::PathBuf;
use std::sync::Arc;

use cooklang_reports::{Config, render_template_with_config};
use cooklang_reports_nutrition::NutritionExtension;
use cookmd_nutrition_client::Client;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ingredient-items.json")
}

/// The item one line is sent as, or null when nothing is sent.
async fn sent_item(line: String) -> Value {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/aggregate"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [], "failures": [],
            "totals": {
                "mass_g": 0.0,
                "macros": { "kcal": 0.0, "protein_g": 0.0, "fat_g": 0.0, "carb_g": 0.0,
                            "fiber_g": 0.0, "sugar_g": 0.0, "sat_fat_g": 0.0 },
                "micros": {}, "vitamins": {}, "confidence": "confirmed",
                "is_partial": false, "included_count": 0, "failed_count": 0
            },
            "confidence_breakdown": {
                "confirmed_items": 0, "partial_items": 0, "estimated_items": 0,
                "estimated_ingredients": [], "estimated_share_of_micronutrients": null
            }
        })))
        .mount(&server)
        .await;

    let base = server.uri();
    tokio::task::spawn_blocking(move || {
        let extension = NutritionExtension::new(Arc::new(Client::new(base)));
        let config = Config::builder().build().with_extension(extension);
        let template =
            "{% set agg = aggregate_nutrition(ingredients) %}{{ agg.totals.included_count }}";
        render_template_with_config(&line, template, &config).unwrap()
    })
    .await
    .unwrap();

    let requests = server.received_requests().await.unwrap();
    let Some(request) = requests.last() else {
        return Value::Null;
    };
    let body: Value = serde_json::from_slice(&request.body).unwrap();
    body["items"].get(0).cloned().unwrap_or(Value::Null)
}

#[tokio::test(flavor = "multi_thread")]
async fn every_line_is_sent_as_the_fixture_says() {
    let text = std::fs::read_to_string(fixture_path()).unwrap();
    let cases: Vec<Value> = serde_json::from_str(&text).unwrap();
    assert!(!cases.is_empty());

    let mut actual = Vec::new();
    for case in &cases {
        let line = case["line"].as_str().unwrap();
        actual.push(json!({ "line": line, "item": sent_item(line.to_string()).await }));
    }

    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        let mut text = serde_json::to_string_pretty(&actual).unwrap();
        text.push('\n');
        std::fs::write(fixture_path(), text).unwrap();
        return;
    }
    for (case, actual) in cases.iter().zip(&actual) {
        assert_eq!(case, actual);
    }
}
