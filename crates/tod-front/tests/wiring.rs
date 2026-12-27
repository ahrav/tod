#![cfg(target_os = "linux")]

use std::net::TcpListener;

use serde_json::{Value, json};

#[path = "wiring/peers.rs"]
mod peers;

use peers::{HOST_NAME, Peers, Scene, answer, waived};

const FAULT: &str = r#"{"body":"","headers":{},"statusCode":502}"#;
const NO_ANSWER: &str = r#"Error: "the connection ended with no answer""#;

fn asked() -> String {
    "runtime: GET /2018-06-01/runtime/invocation/next HTTP/1.0 | Host: RUNTIME".to_owned()
}

fn posted(id: &str, document: &str) -> String {
    let length = document.len();
    format!(
        "runtime: POST /2018-06-01/runtime/invocation/{id}/response HTTP/1.0 | Host: RUNTIME | Content-Length: {length} || {document} || descriptors +0"
    )
}

fn three_reads() -> [String; 3] {
    ["root", "key", "cert"].map(|name| {
        format!(
            "reader: GET /systemsmanager/parameters/get?withDecryption=true&name=%2Ffront%2F{name} HTTP/1.0 | Host: localhost | X-Aws-Parameters-Secrets-Token: a-token"
        )
    })
}

fn sent(line: &str, principal: &str, body: &str) -> String {
    let length = body.len();
    format!(
        "host: Full | a client certificate | SNI {HOST_NAME} | {line} HTTP/1.1 | Host: {HOST_NAME} | x-tod-principal: {principal} | Content-Length: {length} | Connection: close || {body}"
    )
}

fn logged(id: &str, fault: &str) -> String {
    format!("log: front: {id}: {fault}")
}

fn ended(fault: &str) -> String {
    format!("end: exit status: 1 | {fault}")
}

fn event(method: &str, path: &str, principal: &str, body: Value) -> Value {
    json!({
        "httpMethod": method, "body": body, "isBase64Encoded": false,
        "requestContext": { "resourcePath": path, "identity": { "userArn": principal } },
    })
}

fn text(event: Value) -> String {
    event.to_string()
}

fn three_served_events(peers: &Peers) {
    let first = json!({
        "httpMethod": "POST", "path": "/own/path", "body": "one", "isBase64Encoded": false,
        "headers": { "x-tod-principal": "arn:own", "Host": "own.example", "X-Own": "own" },
        "multiValueHeaders": { "x-tod-principal": ["arn:own"], "Host": ["own.example"] },
        "queryStringParameters": { "own": "query" },
        "requestContext": {
            "resourcePath": "/v1/intake", "path": "/own/path", "domainName": "own.example",
            "identity": { "userArn": "arn:one", "caller": "own-caller", "user": "own-user" },
        },
    });
    let mut second = event("PUT", "/v1/operator", "arn:two", json!("dHdvIMOp"));
    second["isBase64Encoded"] = json!(true);
    let third = event("GET", "/v1/health", "arn:three", Value::Null);
    let scene = Scene {
        name: "three served events",
        events: [first, second, third].map(text).into(),
        answers: [
            answer(
                "202 Accepted",
                "Content-Type: application/json\r\n",
                r#"{"a":1}"#,
            ),
            answer("200 OK", "X: y\r\nContent-Type: text/plain\r\n", "done é"),
            answer("400 Bad Request", "Content-Type: text/html\r\n", "no"),
        ]
        .into(),
        ..Scene::default()
    };
    let [root, key, certificate] = three_reads();
    let stated = [
        asked(),
        root,
        key,
        certificate,
        sent("POST /v1/intake", "arn:one", "one"),
        posted(
            "id-1",
            r#"{"body":"{\"a\":1}","headers":{"Content-Type":"application/json"},"statusCode":202}"#,
        ),
        asked(),
        sent("PUT /v1/operator", "arn:two", "two é"),
        posted(
            "id-2",
            r#"{"body":"done é","headers":{"Content-Type":"text/plain"},"statusCode":200}"#,
        ),
        asked(),
        sent("GET /v1/health", "arn:three", ""),
        posted(
            "id-3",
            r#"{"body":"no","headers":{"Content-Type":"text/html"},"statusCode":400}"#,
        ),
        asked(),
        ended(NO_ANSWER),
    ];
    peers.play(scene, &stated);
}

fn faults_between_served_events(peers: &Peers) {
    let served = |principal: &str| text(event("POST", "/v1/intake", principal, json!("sent")));
    let mut unnamed = event("POST", "/v1/intake", "", json!("unnamed"));
    unnamed["requestContext"]["identity"] = json!({ "caller": "own-caller" });
    let scene = Scene {
        name: "faults between served events",
        events: [
            served("arn:one"),
            text(unnamed),
            served("arn:three"),
            "<no JSON>".to_owned(),
            served("arn:five"),
            served("arn:six"),
        ]
        .into(),
        answers: [
            answer("202 Accepted", "", "taken"),
            answer("200 OK", "", b"no text \xff"),
            b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nshort".to_vec(),
            answer("503 Service Unavailable", "", ""),
        ]
        .into(),
        ..Scene::default()
    };
    let [root, key, certificate] = three_reads();
    let sent = |principal| sent("POST /v1/intake", principal, "sent");
    let stated = [
        asked(),
        root,
        key,
        certificate,
        sent("arn:one"),
        posted("id-1", r#"{"body":"taken","headers":{},"statusCode":202}"#),
        asked(),
        posted("id-2", FAULT),
        asked(),
        sent("arn:three"),
        posted("id-3", FAULT),
        asked(),
        posted("id-4", FAULT),
        asked(),
        sent("arn:five"),
        posted("id-5", FAULT),
        asked(),
        sent("arn:six"),
        posted("id-6", r#"{"body":"","headers":{},"statusCode":503}"#),
        asked(),
        logged("id-2", "the gateway names no caller"),
        logged("id-3", "invalid utf-8 sequence of 1 bytes from index 8"),
        logged("id-4", "expected value at line 1 column 1"),
        logged("id-5", "the answer has 5 bytes and states Some(9)"),
        ended(NO_ANSWER),
    ];
    peers.play(scene, &stated);
}

fn two_events() -> [String; 2] {
    ["arn:one", "arn:two"].map(|principal| text(event("POST", "/v1/intake", principal, json!(""))))
}

fn a_host_under_the_second_root(peers: &Peers) {
    let scene = Scene {
        name: "a host under the second root",
        events: two_events().into(),
        under_the_second_root: true,
        ..Scene::default()
    };
    let [root, key, certificate] = three_reads();
    let refused = "the host's certificate is refused: UnknownIssuer";
    let stated = [
        asked(),
        root,
        key,
        certificate,
        posted("id-1", FAULT),
        asked(),
        posted("id-2", FAULT),
        asked(),
        "host: a connection with no whole request".to_owned(),
        "host: a connection with no whole request".to_owned(),
        logged("id-1", refused),
        logged("id-2", refused),
        ended(NO_ANSWER),
    ];
    peers.play(scene, &stated);
}

fn a_session_token_that_is_not_set(peers: &Peers) {
    let scene = Scene {
        name: "a session token that is not set",
        unset: "AWS_SESSION_TOKEN",
        events: two_events().into(),
        ..Scene::default()
    };
    let stated = [
        asked(),
        posted("id-1", FAULT),
        asked(),
        posted("id-2", FAULT),
        asked(),
        logged("id-1", "AWS_SESSION_TOKEN is not set"),
        logged("id-2", "AWS_SESSION_TOKEN is not set"),
        ended(NO_ANSWER),
    ];
    peers.play(scene, &stated);
}

fn a_runtime_interface_s_address_that_is_not_set(peers: &Peers) {
    let scene = Scene {
        name: "a runtime interface's address that is not set",
        unset: "AWS_LAMBDA_RUNTIME_API",
        events: two_events().into(),
        ..Scene::default()
    };
    let stated = [ended(r#"Error: "AWS_LAMBDA_RUNTIME_API is not set""#)];
    peers.play(scene, &stated);
}

#[test]
fn the_built_program_is_wired_to_its_peers() {
    let reader_port = match TcpListener::bind("127.0.0.1:2773") {
        Ok(listener) => listener,
        Err(fault) => {
            let arm =
                format!("the front's scenes bind 127.0.0.1:2773, and the bind reads: {fault}");
            return waived("reader-port", &arm);
        }
    };
    let peers = Peers::new(reader_port);
    three_served_events(&peers);
    faults_between_served_events(&peers);
    a_host_under_the_second_root(&peers);
    a_session_token_that_is_not_set(&peers);
    a_runtime_interface_s_address_that_is_not_set(&peers);
}
