mod config;
mod dingtalk;
mod engine_api;
mod issues;
mod project_template;
mod relay;
mod state;
mod supervisor;
mod workspace;
mod workflow_edit;
mod workflow_meta;

use axum::{
    extract::{Multipart, Path, Query, Request, State as AxumState},
    http::StatusCode,
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Json, Response,
    },
    routing::{get, post, put},
    Router,
};
use base64::Engine as _;
use std::sync::atomic::Ordering;
use config::{AppConfig, Project};
use project_template::NewProjectInput;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use state::AppState;
use std::collections::HashMap;
use tokio_stream::StreamExt;
use tower_http::{
    cors::CorsLayer,
    services::{ServeDir, ServeFile},
};

struct ApiError(String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (StatusCode::BAD_REQUEST, Json(json!({ "error": self.0 }))).into_response()
    }
}

impl From<String> for ApiError {
    fn from(value: String) -> Self {
        Self(value)
    }
}

type ApiResult<T> = Result<Json<T>, ApiError>;

fn new_id() -> String {
    format!("p{}", chrono::Utc::now().timestamp_millis())
}

fn validate_port(port: u16) -> Result<(), String> {
    if port < 1024 {
        return Err("端口需要大于 1023".to_string());
    }
    Ok(())
}

fn ensure_unique_port(cfg: &AppConfig, port: u16, except_id: Option<&str>) -> Result<(), String> {
    if let Some(other) = cfg
        .projects
        .iter()
        .find(|p| p.port == port && Some(p.id.as_str()) != except_id)
    {
        return Err(format!("端口 {port} 已被项目「{}」占用", other.name));
    }
    Ok(())
}

fn validate_repo(repo: &str) -> Result<(), String> {
    let (owner, name) = repo
        .split_once('/')
        .ok_or_else(|| "仓库要写成 owner/repo".to_string())?;
    let ok = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !ok(owner) || !ok(name) {
        return Err("仓库要写成 owner/repo，只允许字母、数字、-、_、.".to_string());
    }
    Ok(())
}

fn validate_label(label: &str, field: &str) -> Result<(), String> {
    if label.trim().is_empty() || label.chars().any(|c| c.is_whitespace()) {
        return Err(format!("{field}不能为空，也不能包含空格"));
    }
    Ok(())
}

async fn project_by_id(state: &AppState, id: &str) -> Result<Project, ApiError> {
    let cfg = state.config.read().await;
    cfg.projects
        .iter()
        .find(|project| project.id == id)
        .cloned()
        .ok_or_else(|| ApiError("项目不存在".to_string()))
}

async fn save_config_state(state: &AppState, cfg: AppConfig) -> Result<(), ApiError> {
    config::save(&cfg)?;
    {
        let mut guard = state.config.write().await;
        *guard = cfg;
    }
    state.emit(json!({ "type": "config-changed" }));
    Ok(())
}

// ---------------------------------------------------------------- config

async fn get_config(AxumState(state): AxumState<AppState>) -> ApiResult<AppConfig> {
    Ok(Json(state.config.read().await.clone()))
}

async fn put_config(
    AxumState(state): AxumState<AppState>,
    Json(cfg): Json<AppConfig>,
) -> Result<StatusCode, ApiError> {
    save_config_state(&state, cfg).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn home() -> ApiResult<Value> {
    Ok(Json(json!({
        "home": dirs::home_dir().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
    })))
}

async fn detect_engine(AxumState(state): AxumState<AppState>) -> ApiResult<Value> {
    let configured = state.config.read().await.engine_path.clone();
    match supervisor::resolve_engine(&configured) {
        Ok(path) => {
            let version = tokio::process::Command::new(&path)
                .arg("--version")
                .output()
                .await
                .ok()
                .map(|out| {
                    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if text.is_empty() {
                        String::from_utf8_lossy(&out.stderr).trim().to_string()
                    } else {
                        text
                    }
                })
                .unwrap_or_default();
            Ok(Json(json!({
                "found": true,
                "path": path.to_string_lossy(),
                "version": version,
                "bundled": false,
                "error": null,
            })))
        }
        Err(e) => Ok(Json(json!({
            "found": false,
            "path": "",
            "version": "",
            "bundled": false,
            "error": e,
        }))),
    }
}

async fn list_models() -> ApiResult<Value> {
    let Some(binary) = supervisor::resolve_binary("opencode") else {
        return Ok(Json(json!({
            "models": [],
            "error": "没有找到 opencode 命令，无法读取模型列表",
        })));
    };
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        tokio::process::Command::new(binary).arg("models").output(),
    )
    .await;
    match output {
        Ok(Ok(out)) if out.status.success() => {
            let mut models: Vec<String> = String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect();
            models.sort();
            models.dedup();
            Ok(Json(json!({ "models": models, "error": null })))
        }
        Ok(Ok(out)) => Ok(Json(json!({
            "models": [],
            "error": format!("opencode models 失败：{}", String::from_utf8_lossy(&out.stderr).trim()),
        }))),
        Ok(Err(e)) => Ok(Json(json!({
            "models": [],
            "error": format!("无法运行 opencode：{e}"),
        }))),
        Err(_) => Ok(Json(json!({
            "models": [],
            "error": "opencode models 超时",
        }))),
    }
}

// -------------------------------------------------------------- projects

#[derive(Serialize)]
struct CreateProjectResult {
    project: Project,
    warnings: Vec<String>,
    validation: String,
    valid: bool,
}

async fn validate_workflow(state: &AppState, path: &std::path::Path) -> (bool, String) {
    let configured = state.config.read().await.engine_path.clone();
    let binary = match supervisor::resolve_engine(&configured) {
        Ok(binary) => binary,
        Err(e) => return (false, e),
    };
    let dir = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let mut cmd = tokio::process::Command::new(binary);
    cmd.arg("validate").arg(path).current_dir(dir);
    for (key, value) in config::read_env_file(&dir.join(".env")) {
        cmd.env(key, value);
    }
    match cmd.output().await {
        Ok(output) => {
            let mut text = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if !err.is_empty() {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&err);
            }
            (output.status.success(), text)
        }
        Err(e) => (false, format!("无法运行引擎校验：{e}")),
    }
}

async fn preview_project(
    AxumState(state): AxumState<AppState>,
    Json(input): Json<NewProjectInput>,
) -> ApiResult<String> {
    let relay_port = state.config.read().await.relay_port;
    Ok(Json(project_template::render(
        &input,
        "preview",
        "~/AgentDeck/workspaces/preview",
        relay_port,
    )))
}

async fn create_project(
    AxumState(state): AxumState<AppState>,
    Json(input): Json<NewProjectInput>,
) -> ApiResult<CreateProjectResult> {
    validate_repo(&input.repo)?;
    validate_label(&input.status_todo, "待办状态")?;
    validate_label(&input.status_doing, "进行中状态")?;
    validate_label(&input.status_review, "评审状态")?;
    validate_label(&input.status_done, "完成状态")?;
    validate_port(input.port)?;

    let dir = std::path::PathBuf::from(input.directory.trim());
    if !dir.is_absolute() {
        return Err(ApiError("项目目录需要是绝对路径".to_string()));
    }
    let workflow_path = dir.join("WORKFLOW.md");
    if workflow_path.exists() {
        return Err(ApiError(format!(
            "{} 已存在，请换一个目录，或用「导入已有 WORKFLOW.md」",
            workflow_path.display()
        )));
    }

    let mut cfg = state.config.read().await.clone();
    ensure_unique_port(&cfg, input.port, None)?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| ApiError(format!("无法创建目录 {}: {e}", dir.display())))?;

    let project_id = new_id();
    let home = dirs::home_dir().ok_or_else(|| ApiError("找不到用户目录".to_string()))?;
    let workspace_root = home
        .join("AgentDeck")
        .join("workspaces")
        .join(&project_id)
        .to_string_lossy()
        .to_string();

    let rendered = project_template::render(&input, &project_id, &workspace_root, cfg.relay_port);
    std::fs::write(&workflow_path, rendered)
        .map_err(|e| ApiError(format!("写入 WORKFLOW.md 失败：{e}")))?;

    let token = input
        .token
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    let mut warnings = Vec::new();

    if let Some(token) = token.as_deref() {
        let env_path = dir.join(".env");
        let mut content = std::fs::read_to_string(&env_path).unwrap_or_default();
        for key in ["AGENTDECK_GITHUB_TOKEN", "GH_TOKEN"] {
            let has = content.lines().any(|line| line.starts_with(&format!("{key}=")));
            if !has {
                if !content.is_empty() && !content.ends_with('\n') {
                    content.push('\n');
                }
                content.push_str(&format!("{key}={token}\n"));
            }
        }
        std::fs::write(&env_path, content)
            .map_err(|e| ApiError(format!("写入 .env 失败：{e}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&env_path, std::fs::Permissions::from_mode(0o600));
        }
        if input.create_labels {
            warnings.extend(
                project_template::ensure_labels(&state.client, token, &input.repo, &input).await,
            );
        }
        cfg.github_token = token.to_string();
    } else {
        warnings.push(
            "没有填写 GitHub Token：引擎需要 AGENTDECK_GITHUB_TOKEN / GH_TOKEN 才能拉取仓库、推送和创建 PR。"
                .to_string(),
        );
    }

    let env_path = dir.join(".env");
    let project = Project {
        id: project_id,
        name: if input.name.trim().is_empty() {
            input.repo.clone()
        } else {
            input.name.trim().to_string()
        },
        workflow_path: workflow_path.to_string_lossy().to_string(),
        port: input.port,
        env_file: env_path
            .is_file()
            .then(|| env_path.to_string_lossy().to_string()),
        auto_start: false,
        repo: input.repo.trim().to_string(),
        base_branch: input.base_branch.trim().to_string(),
    };

    cfg.projects.push(project.clone());
    save_config_state(&state, cfg).await?;

    let (valid, validation) = validate_workflow(&state, &workflow_path).await;
    Ok(Json(CreateProjectResult {
        project,
        warnings,
        validation,
        valid,
    }))
}

#[derive(Deserialize)]
struct ImportInput {
    name: String,
    workflow_path: String,
    port: u16,
}

async fn import_project(
    AxumState(state): AxumState<AppState>,
    Json(input): Json<ImportInput>,
) -> ApiResult<Project> {
    if !std::path::Path::new(&input.workflow_path).is_file() {
        return Err(ApiError(format!("找不到文件：{}", input.workflow_path)));
    }
    validate_port(input.port)?;
    let mut cfg = state.config.read().await.clone();
    ensure_unique_port(&cfg, input.port, None)?;

    let env_file = std::path::Path::new(&input.workflow_path)
        .parent()
        .map(|dir| dir.join(".env"))
        .filter(|env| env.is_file())
        .map(|env| env.to_string_lossy().to_string());

    let meta = workflow_meta::read(std::path::Path::new(&input.workflow_path));
    let project = Project {
        id: new_id(),
        name: if input.name.trim().is_empty() {
            std::path::Path::new(&input.workflow_path)
                .parent()
                .and_then(|dir| dir.file_name())
                .map(|dir| dir.to_string_lossy().to_string())
                .unwrap_or_else(|| "项目".to_string())
        } else {
            input.name.trim().to_string()
        },
        workflow_path: input.workflow_path,
        port: input.port,
        env_file,
        auto_start: false,
        repo: meta.repo.unwrap_or_default(),
        base_branch: meta.base_branch.unwrap_or_default(),
    };
    cfg.projects.push(project.clone());
    save_config_state(&state, cfg).await?;
    Ok(Json(project))
}

async fn update_project(
    AxumState(state): AxumState<AppState>,
    Json(project): Json<Project>,
) -> Result<StatusCode, ApiError> {
    if !std::path::Path::new(&project.workflow_path).is_file() {
        return Err(ApiError(format!("找不到文件：{}", project.workflow_path)));
    }
    validate_port(project.port)?;
    let mut cfg = state.config.read().await.clone();
    ensure_unique_port(&cfg, project.port, Some(&project.id))?;
    let index = cfg
        .projects
        .iter()
        .position(|p| p.id == project.id)
        .ok_or_else(|| ApiError("项目不存在".to_string()))?;
    let port_changed = cfg.projects[index].port != project.port;
    let was_running = state.is_running(&project.id);
    cfg.projects[index] = project.clone();
    save_config_state(&state, cfg).await?;
    if was_running && port_changed {
        supervisor::stop(&state, &project.id)?;
        wait_for_exit(&state, &project.id, 6).await;
        supervisor::start(&state, &project).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_project(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    supervisor::stop(&state, &id)?;
    wait_for_exit(&state, &id, 4).await;
    let mut cfg = state.config.read().await.clone();
    cfg.projects.retain(|p| p.id != id);
    save_config_state(&state, cfg).await?;
    if let Ok(mut logs) = state.logs.lock() {
        logs.remove(&id);
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn wait_for_exit(state: &AppState, project_id: &str, seconds: u64) {
    for _ in 0..(seconds * 10) {
        if !state.is_running(project_id) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

async fn project_status(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<supervisor::ProjectStatus> {
    let project = project_by_id(&state, &id).await?;
    let mut status = supervisor::status(&state, &project);
    if !status.running && engine_api::health(&state.client, project.port).await {
        status.attached = true;
    }
    Ok(Json(status))
}

async fn start_project(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<u32> {
    let project = project_by_id(&state, &id).await?;
    Ok(Json(supervisor::start(&state, &project).await?))
}

async fn stop_project(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    supervisor::stop(&state, &id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn restart_project(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<u32> {
    let project = project_by_id(&state, &id).await?;
    supervisor::stop(&state, &id)?;
    wait_for_exit(&state, &id, 8).await;
    Ok(Json(supervisor::start(&state, &project).await?))
}

async fn project_state(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    let project = project_by_id(&state, &id).await?;
    Ok(Json(
        engine_api::state(&state.client, project.port)
            .await
            .map_err(ApiError)?,
    ))
}

async fn project_runs(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Value> {
    let project = project_by_id(&state, &id).await?;
    let limit = query
        .get("limit")
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(30);
    Ok(Json(
        engine_api::runs(&state.client, project.port, limit)
            .await
            .map_err(ApiError)?,
    ))
}

async fn project_logs(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Vec<supervisor::LogLine>> {
    let limit = query
        .get("limit")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(800);
    let logs = state.logs.lock().map_err(|_| ApiError("日志被占用".to_string()))?;
    Ok(Json(
        logs.get(&id)
            .map(|buf| {
                buf.iter()
                    .rev()
                    .take(limit)
                    .rev()
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default(),
    ))
}

async fn project_states(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    let project = project_by_id(&state, &id).await?;
    let meta = workflow_meta::read(std::path::Path::new(&project.workflow_path));
    let todo = meta
        .active_states
        .first()
        .cloned()
        .unwrap_or_else(|| "status:todo".to_string());
    let doing = meta
        .active_states
        .get(1)
        .cloned()
        .unwrap_or_else(|| "status:doing".to_string());
    let review = meta
        .handoff_state
        .clone()
        .unwrap_or_else(|| "status:review".to_string());
    let done = meta
        .terminal_states
        .first()
        .cloned()
        .unwrap_or_else(|| "status:done".to_string());
    Ok(Json(json!({
        "todo": todo,
        "doing": doing,
        "review": review,
        "done": done,
        "blocked": "status:blocked",
    })))
}

async fn read_workspace_root(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<String> {
    let project = project_by_id(&state, &id).await?;
    let workflow = std::path::Path::new(&project.workflow_path);
    let root = workflow_edit::workspace_root(workflow).unwrap_or_else(|| {
        dirs::home_dir()
            .unwrap_or_default()
            .join("AgentDeck")
            .join("workspaces")
            .join(&project.id)
            .to_string_lossy()
            .to_string()
    });
    Ok(Json(root))
}

async fn read_workflow_settings(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<workflow_edit::WorkflowSettings> {
    let project = project_by_id(&state, &id).await?;
    Ok(Json(workflow_edit::read_settings(std::path::Path::new(
        &project.workflow_path,
    ))))
}

async fn write_workflow_settings(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
    Json(settings): Json<workflow_edit::WorkflowSettings>,
) -> ApiResult<String> {
    let project = project_by_id(&state, &id).await?;
    let path = std::path::PathBuf::from(&project.workflow_path);
    if !path.is_file() {
        return Err(ApiError(format!("找不到文件：{}", project.workflow_path)));
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| ApiError(format!("读取 WORKFLOW.md 失败：{e}")))?;
    let updated = workflow_edit::apply_settings(&text, &settings);
    let temp = path.with_file_name("WORKFLOW.md.agentdeck.tmp");
    std::fs::write(&temp, updated)
        .map_err(|e| ApiError(format!("写入临时文件失败：{e}")))?;
    let (valid, validation) = validate_workflow(&state, &temp).await;
    if !valid {
        let _ = std::fs::remove_file(&temp);
        return Err(ApiError(format!("校验没通过，未保存：\n{validation}")));
    }
    std::fs::rename(&temp, &path)
        .map_err(|e| ApiError(format!("替换 WORKFLOW.md 失败：{e}")))?;
    Ok(Json(validation))
}

async fn read_project_model(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
) -> ApiResult<String> {
    let project = project_by_id(&state, &id).await?;
    Ok(Json(
        workflow_edit::read_model(std::path::Path::new(&project.workflow_path))
            .unwrap_or_default(),
    ))
}

#[derive(Deserialize)]
struct ModelInput {
    model: String,
}

async fn write_project_model(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<ModelInput>,
) -> Result<StatusCode, ApiError> {
    let project = project_by_id(&state, &id).await?;
    workflow_edit::write_model(
        std::path::Path::new(&project.workflow_path),
        input.model.trim(),
    )?;
    Ok(StatusCode::NO_CONTENT)
}

// ----------------------------------------------------------------- issues

async fn workspace_changes(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<issues::WorkspaceChanges> {
    let project = project_by_id(&state, &id).await?;
    let identifier = query
        .get("identifier")
        .cloned()
        .ok_or_else(|| ApiError("缺少 identifier".to_string()))?;
    Ok(Json(issues::workspace_changes(&project, &identifier).await?))
}

#[derive(Deserialize)]
struct CommitInput {
    identifier: String,
    #[serde(default)]
    message: String,
}

async fn commit_and_push(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<CommitInput>,
) -> ApiResult<issues::CommitResult> {
    let project = project_by_id(&state, &id).await?;
    let cfg = state.config.read().await.clone();
    let token = issues::token_for(&project, &cfg.github_token).ok();
    Ok(Json(
        issues::commit_and_push(
            &project,
            &input.identifier,
            &input.message,
            token.as_deref(),
        )
        .await?,
    ))
}

#[derive(Deserialize)]
struct DraftInput {
    text: String,
    #[serde(default = "default_kind")]
    kind: String,
}

fn default_kind() -> String {
    "bug".to_string()
}

async fn draft_issue(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<DraftInput>,
) -> ApiResult<issues::IssueDraft> {
    if input.text.trim().is_empty() {
        return Err(ApiError("先写点内容".to_string()));
    }
    let project = project_by_id(&state, &id).await?;
    Ok(Json(issues::draft(&project, &input.text, &input.kind).await))
}

#[derive(Deserialize)]
struct CreateIssueInput {
    title: String,
    body: String,
    #[serde(default = "default_kind")]
    kind: String,
    #[serde(default)]
    image_paths: Vec<String>,
}

async fn create_issue(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<CreateIssueInput>,
) -> ApiResult<issues::CreatedIssue> {
    let project = project_by_id(&state, &id).await?;
    let cfg = state.config.read().await.clone();
    let token = issues::token_for(&project, &cfg.github_token)?;
    let repo = issues::repo_for(&project)?;
    let base = issues::base_branch_for(&project);
    let todo = issues::todo_label_for(&project);
    let extra_labels =
        workflow_meta::read(std::path::Path::new(&project.workflow_path)).extra_issue_labels();
    Ok(Json(
        issues::create(
            &token,
            &repo,
            &base,
            &todo,
            &extra_labels,
            issues::NewIssue {
                title: &input.title,
                body: &input.body,
                kind: &input.kind,
                images: &input.image_paths,
            },
        )
        .await?,
    ))
}

#[derive(Deserialize)]
struct SetStateInput {
    identifier: String,
    target: String,
}

async fn set_issue_state(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
    Json(input): Json<SetStateInput>,
) -> Result<StatusCode, ApiError> {
    let project = project_by_id(&state, &id).await?;
    let cfg = state.config.read().await.clone();
    let token = issues::token_for(&project, &cfg.github_token)?;
    let repo = issues::repo_for(&project)?;
    issues::set_state(&project, &token, &repo, &input.identifier, &input.target).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn issue_states(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<HashMap<String, String>> {
    let project = project_by_id(&state, &id).await?;
    let identifiers: Vec<String> = query
        .get("ids")
        .map(|ids| {
            ids.split(',')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let cfg = state.config.read().await.clone();
    let token = issues::token_for(&project, &cfg.github_token)?;
    let repo = issues::repo_for(&project)?;
    Ok(Json(
        issues::issue_states(&project, &token, &repo, &identifiers).await?,
    ))
}

async fn upload(
    AxumState(_state): AxumState<AppState>,
    Path(_id): Path<String>,
    mut multipart: Multipart,
) -> ApiResult<Value> {
    let dir = std::env::temp_dir()
        .join("agentdeck-web")
        .join("uploads")
        .join(chrono::Utc::now().timestamp_millis().to_string());
    std::fs::create_dir_all(&dir)
        .map_err(|e| ApiError(format!("无法创建上传目录：{e}")))?;
    let mut paths = Vec::new();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError(format!("读取上传内容失败：{e}")))?
    {
        let Some(name) = field.file_name().map(str::to_string) else {
            continue;
        };
        let bytes = field
            .bytes()
            .await
            .map_err(|e| ApiError(format!("读取文件失败：{e}")))?;
        let path = dir.join(&name);
        std::fs::write(&path, &bytes)
            .map_err(|e| ApiError(format!("保存文件失败：{e}")))?;
        paths.push(path.to_string_lossy().to_string());
    }
    Ok(Json(json!({ "paths": paths })))
}

async fn opencode(
    AxumState(state): AxumState<AppState>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult<Value> {
    let project = project_by_id(&state, &id).await?;
    let cfg = state.config.read().await.clone();
    let session = match query.get("identifier") {
        Some(identifier) => {
            engine_api::latest_session(&state.client, project.port, identifier).await
        }
        None => None,
    };
    Ok(Json(json!({
        "url": cfg.opencode_url.trim_end_matches('/'),
        "session_id": session,
    })))
}

// -------------------------------------------------------------- dingtalk

async fn test_dingtalk(AxumState(state): AxumState<AppState>) -> ApiResult<String> {
    let cfg = state.config.read().await.dingtalk.clone();
    if cfg.webhook_url.trim().is_empty() {
        return Err(ApiError("请先填写钉钉机器人 Webhook 地址".to_string()));
    }
    let payload = dingtalk::test_payload("AgentDeck Web");
    dingtalk::send(&state.client, &cfg, &payload, None).await?;
    Ok(Json("测试消息已发送，请查看钉钉群".to_string()))
}

async fn relay_info(AxumState(state): AxumState<AppState>) -> ApiResult<Value> {
    let port = state.config.read().await.relay_port;
    let running = state.relay_running.load(Ordering::SeqCst);
    Ok(Json(json!({ "port": port, "running": running })))
}

async fn basic_auth(req: Request, next: Next, expected: Option<(String, String)>) -> Response {
    let Some((user, password)) = expected else {
        return next.run(req).await;
    };
    let header = req
        .headers()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let ok = header
        .strip_prefix("Basic ")
        .and_then(|encoded| base64::engine::general_purpose::STANDARD.decode(encoded.trim()).ok())
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .map(|decoded| decoded == format!("{user}:{password}"))
        .unwrap_or(false);
    if ok {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [("WWW-Authenticate", "Basic realm=\"AgentDeck\"")],
            "需要登录",
        )
            .into_response()
    }
}

// ----------------------------------------------------------------- events

async fn events(AxumState(state): AxumState<AppState>) -> impl IntoResponse {
    let rx = state.events.subscribe();
    let stream = tokio_stream::wrappers::BroadcastStream::new(rx).filter_map(|message| match message {
        Ok(value) => {
            let name = value
                .get("type")
                .and_then(|value| value.as_str())
                .unwrap_or("message")
                .to_string();
            Some(Ok::<Event, std::convert::Infallible>(
                Event::default().event(name).json_data(value).unwrap(),
            ))
        }
        Err(_) => None,
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

#[tokio::main]
async fn main() {
    let cfg = config::load();
    let state = AppState::new(cfg);

    let relay_state = state.clone();
    let relay_port = state.config.read().await.relay_port;
    tokio::spawn(async move {
        if let Err(e) = relay::start(relay_state, relay_port).await {
            eprintln!("agentdeck-web: 本地通知转发启动失败: {e}");
        }
    });

    let auto_state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let projects = auto_state.config.read().await.projects.clone();
        for project in projects.into_iter().filter(|p| p.auto_start) {
            if let Err(e) = supervisor::start(&auto_state, &project).await {
                auto_state.push_log(
                    &project.id,
                    "system",
                    format!("自动启动 {} 失败：{e}", project.name),
                );
            }
        }
    });

    let api = Router::new()
        .route("/config", get(get_config).put(put_config))
        .route("/home", get(home))
        .route("/engine", get(detect_engine))
        .route("/models", get(list_models))
        .route("/events", get(events))
        .route("/relay", get(relay_info))
        .route("/dingtalk/test", post(test_dingtalk))
        .route("/projects/preview", post(preview_project))
        .route("/projects", post(create_project))
        .route("/projects/import", post(import_project))
        .route("/projects/:id", put(update_project).delete(remove_project))
        .route("/projects/:id/status", get(project_status))
        .route("/projects/:id/start", post(start_project))
        .route("/projects/:id/stop", post(stop_project))
        .route("/projects/:id/restart", post(restart_project))
        .route("/projects/:id/state", get(project_state))
        .route("/projects/:id/runs", get(project_runs))
        .route("/projects/:id/logs", get(project_logs))
        .route("/projects/:id/states", get(project_states))
        .route(
            "/projects/:id/model",
            get(read_project_model).put(write_project_model),
        )
        .route("/projects/:id/workspace-root", get(read_workspace_root))
        .route(
            "/projects/:id/settings",
            get(read_workflow_settings).put(write_workflow_settings),
        )
        .route("/projects/:id/changes", get(workspace_changes))
        .route("/projects/:id/commit", post(commit_and_push))
        .route("/projects/:id/issues/draft", post(draft_issue))
        .route("/projects/:id/issues", post(create_issue))
        .route("/projects/:id/issues/state", post(set_issue_state))
        .route("/projects/:id/issues/states", get(issue_states))
        .route("/projects/:id/upload", post(upload))
        .route("/projects/:id/opencode", get(opencode))
        .with_state(state);

    let static_dir =
        std::env::var("AGENTDECK_WEB_STATIC").unwrap_or_else(|_| "frontend/dist".to_string());
    let serve = ServeDir::new(&static_dir)
        .not_found_service(ServeFile::new(format!("{static_dir}/index.html")));

    let mut app = Router::new()
        .nest("/api", api)
        .fallback_service(serve)
        .layer(CorsLayer::permissive());

    let auth = std::env::var("AGENTDECK_WEB_USER")
        .ok()
        .zip(std::env::var("AGENTDECK_WEB_PASSWORD").ok())
        .filter(|(user, password)| !user.is_empty() && !password.is_empty());
    if auth.is_some() {
        app = app.layer(middleware::from_fn(move |req, next| {
            let auth = auth.clone();
            async move { basic_auth(req, next, auth).await }
        }));
    }

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(8787);
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let addr = format!("{host}:{port}");
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("无法监听 {addr}: {e}"));
    println!("agentdeck-web listening on http://{addr}");
    axum::serve(listener, app).await.expect("server failed");
}
