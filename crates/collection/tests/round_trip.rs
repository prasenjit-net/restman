use restman_collection::*;
use serde_json::{Value, json};

const SHOP: &str = include_str!("fixtures/shop.postman_collection.json");

fn shop() -> Document<Collection> {
    Document::<Collection>::parse(SHOP).unwrap()
}

#[test]
fn an_unedited_collection_is_written_back_byte_for_byte() {
    assert_eq!(shop().to_json().unwrap(), SHOP);
}

#[test]
fn an_edit_changes_only_the_lines_it_touches() {
    let mut document = shop();
    let Item::Folder(orders) = &mut document.content.item[0] else {
        panic!("expected a folder");
    };
    let Item::Request(create) = &mut orders.item[0] else {
        panic!("expected a request");
    };
    create.name = Some("Place order".into());
    assert_eq!(
        document.to_json().unwrap(),
        SHOP.replace("\"Create order\"", "\"Place order\"")
    );
}

#[test]
fn reordering_items_keeps_their_content() {
    let mut document = shop();
    document.content.item.reverse();
    let written: Value = serde_json::from_str(&document.to_json().unwrap()).unwrap();
    let mut expected: Value = serde_json::from_str(SHOP).unwrap();
    expected["item"].as_array_mut().unwrap().reverse();
    assert_eq!(written, expected);
}

#[test]
fn removing_a_field_really_removes_it() {
    let mut document = shop();
    document.content.variable.clear();
    let Item::Folder(orders) = &mut document.content.item[0] else {
        panic!("expected a folder");
    };
    orders.auth = None;
    let written: Value = serde_json::from_str(&document.to_json().unwrap()).unwrap();
    assert!(written.get("variable").is_none());
    assert!(written["item"][0].get("auth").is_none());
}

#[test]
fn accessors_read_the_model() {
    let collection = shop().content;
    assert_eq!(
        collection.info.description.as_ref().unwrap().text(),
        "Orders and *products*"
    );
    let requests = collection.requests();
    let summary: Vec<_> = requests
        .iter()
        .map(|item| (item.request.method(), item.request.url()))
        .collect();
    assert_eq!(
        summary,
        [
            ("POST", "{{base}}/orders/:region?dry=1".to_owned()),
            ("PUT", "http://localhost:8080/upload".to_owned()),
            ("GET", "https://example.com/ping".to_owned()),
        ]
    );
    let script = requests[0].event[0].script.as_ref().unwrap();
    assert!(script.source().contains("{\n  pm.response"));
    let RequestSpec::Full(create) = &requests[0].request else {
        panic!("expected a full request");
    };
    assert_eq!(create.body.as_ref().unwrap().raw_language(), Some("json"));
    let RequestSpec::Full(upload) = &requests[1].request else {
        panic!("expected a full request");
    };
    let form = &upload.body.as_ref().unwrap().formdata;
    assert!(form[0].is_file() && form[1].is_file() && !form[2].is_file());
    assert_eq!(collection.variable[1].value_text(), "3");
}

#[test]
fn a_url_without_raw_is_assembled_from_its_parts() {
    let url: Url = serde_json::from_value(json!({
        "protocol": "https", "host": ["api", "example", "com"], "port": "8443",
        "path": ["v1", {"type": "string", "value": "users"}],
        "query": [{"key": "a", "value": "1"}, {"key": "off", "value": "x", "disabled": true},
                  {"key": "flag", "value": null}, {"key": "blank", "value": ""}],
        "hash": "top"
    }))
    .unwrap();
    assert_eq!(
        url.text(),
        "https://api.example.com:8443/v1/users?a=1&flag&blank=#top"
    );
}

#[test]
fn raw_headers_are_split_into_lines() {
    let headers = Headers::Raw("Accept: text/html\n// X-Old: a:b\n".into()).to_list();
    assert_eq!(
        (headers[0].key(), headers[0].value_text().as_str()),
        ("Accept", "text/html")
    );
    assert_eq!(
        (headers[1].key(), headers[1].value_text().as_str()),
        ("X-Old", "a:b")
    );
    assert!(headers[1].disabled);
}

#[test]
fn auth_parameters_are_read_and_set_in_both_layouts() {
    for scheme in [
        json!([{"key": "username", "value": "ada"}]),
        json!({"username": "ada"}),
    ] {
        let mut auth: Auth =
            serde_json::from_value(json!({"type": "basic", "basic": scheme})).unwrap();
        assert_eq!(auth.param("username"), Some(&json!("ada")));
        auth.set_param("username", "bob");
        auth.set_param("password", "secret");
        assert_eq!(auth.param("username"), Some(&json!("bob")));
        assert_eq!(auth.param("password"), Some(&json!("secret")));
    }
}

#[test]
fn new_collections_can_be_read_back() {
    let mut collection = Collection::new("Fresh");
    collection.item.push(Item::Request(Box::new(RequestItem {
        name: Some("Get".into()),
        request: RequestSpec::Full(Box::new(Request {
            method: Some("GET".into()),
            url: Some(Url::Raw("https://example.com".into())),
            ..Request::default()
        })),
        ..RequestItem::default()
    })));
    let text = Document::new(collection.clone()).to_json().unwrap();
    assert_eq!(
        Document::<Collection>::parse(&text).unwrap().content,
        collection
    );
}

#[test]
fn environments_round_trip_and_expose_flags() {
    let text = "{\n  \"id\": \"e1\",\n  \"name\": \"Dev\",\n  \"values\": [\n    {\n      \"key\": \"token\",\n      \"value\": \"s\",\n      \"type\": \"secret\",\n      \"enabled\": false\n    },\n    {\n      \"value\": 5,\n      \"key\": \"n\"\n    }\n  ],\n  \"_postman_variable_scope\": \"environment\"\n}\n";
    let document = Document::<Environment>::parse(text).unwrap();
    let values = &document.content.values;
    assert!(values[0].is_secret() && !values[0].is_enabled());
    assert!(values[1].is_enabled() && values[1].value_text() == "5");
    assert!(!document.content.is_globals());
    assert_eq!(document.to_json().unwrap(), text);
}

#[test]
fn a_byte_order_mark_is_accepted() {
    assert!(Document::<Collection>::parse(&format!("\u{feff}{SHOP}")).is_ok());
}

#[test]
fn unusable_files_are_explained() {
    let error = |text: &str| Document::<Collection>::parse(text).unwrap_err().to_string();
    assert!(error("{").contains("not valid JSON"));
    assert!(error("{}").contains("not a Postman collection"));
    assert!(error(r#"{"collection": {}}"#).contains("API response"));
    assert!(error(r#"{"id": "1", "requests": []}"#).contains("v1"));
    let broken = json!({
        "info": {"name": "x", "schema": SCHEMA_V2_1},
        "item": [{"name": "Outer", "item": [{"name": "Inner"}]}]
    });
    let message = error(&broken.to_string());
    assert!(
        message.contains("Outer") && message.contains("Inner"),
        "{message}"
    );
}

#[test]
fn quirks_seen_in_real_exports_are_kept() {
    let text = json!({
        "info": {"schema": SCHEMA_V2_1},
        "item": [{"name": "a", "request": {"method": "POST", "body": {"mode": "formdata", "formdata": ""}}}]
    })
    .to_string();
    let document = Document::<Collection>::parse(&text).unwrap();
    assert_eq!(document.content.name(), "Untitled collection");
    assert_eq!(document.to_json().unwrap(), text);
}

#[test]
fn clearing_enabled_does_not_bring_back_false() {
    let mut document =
        Document::<Environment>::parse(r#"{"values":[{"key":"a","enabled":false}]}"#).unwrap();
    document.content.values[0].enabled = None;
    assert_eq!(document.to_json().unwrap(), r#"{"values":[{"key":"a"}]}"#);
}

#[test]
fn separators_inside_a_query_value_are_escaped() {
    let url: Url = serde_json::from_value(json!({
        "raw": "stale", "host": ["h"], "path": [],
        "query": [{"key": "a=b", "value": "1&2=3#{{x&y}}é"}]
    }))
    .unwrap();
    assert_eq!(url.text(), "stale");
    assert_eq!(url.request_text(), "h?a%3Db=1%262=3%23{{x&y}}é");
}
