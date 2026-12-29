//! The generated file can be perfectly synchronized and still omit response fields.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::Value;
fn contract() -> Value {
    serde_json::to_value(blog_backend::api::router::openapi_router().into_openapi()).unwrap()
}
#[test]
fn successful_api_operations_describe_every_response_body() {
    let doc = contract();
    let mut absent = Vec::new();
    for (path, methods) in doc["paths"].as_object().unwrap() {
        if !path.starts_with("/api/v1/") {
            continue;
        }
        for (method, operation) in methods.as_object().unwrap() {
            let Some(responses) = operation["responses"].as_object() else {
                continue;
            };
            for (code, response) in responses {
                if !code.starts_with('2') {
                    continue;
                }
                if code == "204" {
                    assert!(response.get("content").is_none());
                    continue;
                }
                let complete = response["content"].as_object().is_some_and(|types| {
                    !types.is_empty()
                        && types.values().all(|media| {
                            media["schema"]
                                .as_object()
                                .is_some_and(|schema| !schema.is_empty())
                        })
                });
                if !complete {
                    absent.push(format!("{method} {path} ({code})"));
                }
            }
        }
    }
    assert!(absent.is_empty(), "Missing success schemas: {absent:?}");
}

#[test]
fn article_contract_distinguishes_details_and_pagination() {
    let doc = contract();
    let schemas = &doc["components"]["schemas"];
    assert_eq!(
        schemas["ArticleSummary"]["properties"]["content_md"],
        Value::Null
    );
    assert!(
        schemas["ArticleSummary"]["required"]
            .as_array()
            .unwrap()
            .contains(&Value::from("published_at"))
    );
    assert!(schemas["ArticleDetail"].to_string().contains("content_md"));
    assert!(
        schemas["PageMeta"]["required"]
            .as_array()
            .unwrap()
            .contains(&Value::from("next_cursor"))
    );
    let states = schemas["ArticleState"]["enum"].as_array().unwrap();
    assert_eq!(states.len(), 5);
    assert!(states.contains(&Value::from("pending")));
    let response = &doc["paths"]["/api/v1/articles"]["get"]["responses"]["200"];
    assert!(
        response["content"]["application/json"]["schema"]["$ref"]
            .as_str()
            .unwrap()
            .contains("ArticleSummary")
    );
}

#[test]
fn public_listener_contract_does_not_expose_metrics() {
    let doc = contract();
    assert!(doc["paths"].get("/metrics").is_none());
    assert!(doc["paths"].get("/readyz").is_some());
}
