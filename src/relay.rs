use crate::dingtalk;
use crate::state::AppState;
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use tokio::net::TcpListener;

async fn health() -> Json<Value> {
    Json(json!({ "ok": true, "service": "agentdeck-relay" }))
}

async fn notify(State(state): State<AppState>, body: Bytes) -> StatusCode {
    match serde_json::from_slice::<Value>(&body) {
        Ok(payload) => handle_payload(&state, None, payload),
        Err(_) => StatusCode::BAD_REQUEST,
    }
}

async fn notify_project(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    body: Bytes,
) -> StatusCode {
    match serde_json::from_slice::<Value>(&body) {
        Ok(payload) => handle_payload(&state, Some(project_id), payload),
        Err(_) => StatusCode::BAD_REQUEST,
    }
}

fn handle_payload(state: &AppState, project_id: Option<String>, payload: Value) -> StatusCode {
    let event = payload
        .get("event_type")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let (project_name, project_id) = {
        let projects = state
            .config
            .try_read()
            .map(|cfg| cfg.projects.clone())
            .unwrap_or_default();
        let found = project_id
            .as_ref()
            .and_then(|id| projects.iter().find(|p| &p.id == id))
            .or_else(|| projects.first());
        match found {
            Some(p) => (Some(p.name.clone()), Some(p.id.clone())),
            None => (None, project_id.clone()),
        }
    };

    let state = state.clone();
    tokio::spawn(async move {
        let cfg = state.config.read().await.clone();
        let (title, text) = dingtalk::build_message(&payload, project_name.as_deref());

        // agent.message payloads carry no event_type; treat them as that event.
        let allowed = if event.is_empty() {
            cfg.dingtalk.events.iter().any(|e| e == "agent.message")
        } else {
            cfg.dingtalk.events.iter().any(|e| e == &event)
        };
        if !allowed {
            return;
        }
        if !cfg.dingtalk.enabled || cfg.dingtalk.webhook_url.trim().is_empty() {
            return;
        }

        let result =
            dingtalk::send(&state.client, &cfg.dingtalk, &payload, project_name.as_deref()).await;
        if let Some(id) = project_id.as_deref() {
            match &result {
                Ok(()) => state.push_log(id, "system", format!("已推送钉钉通知：{title}")),
                Err(e) => state.push_log(id, "system", format!("钉钉通知发送失败：{e}")),
            }
        }
        state.emit(json!({
            "type": "dingtalk-result",
            "ok": result.is_ok(),
            "message": match &result { Ok(()) => "已发送".to_string(), Err(e) => e.clone() },
            "title": title,
            "text": text,
        }));
    });

    StatusCode::ACCEPTED
}

/// Start the webhook relay on 127.0.0.1:<relay_port>. Returns the bound port.
pub async fn start(state: AppState, port: u16) -> Result<u16, String> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| format!("无法监听 127.0.0.1:{port}：{e}"))?;
    state.relay_running.store(true, Ordering::SeqCst);

    let router = Router::new()
        .route("/health", get(health))
        .route("/notify", post(notify))
        .route("/notify/:project_id", post(notify_project))
        .with_state(state.clone());

    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, router).await {
            eprintln!("agentdeck-web: relay stopped: {e}");
        }
        state.relay_running.store(false, Ordering::SeqCst);
    });

    Ok(port)
}
