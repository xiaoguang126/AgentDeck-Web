import type {
  AppConfig,
  CommitResult,
  CreateProjectResult,
  CreatedIssue,
  IssueDraft,
  IssueStates,
  LogLine,
  ModelsInfo,
  NewProjectInput,
  OpenInOpenCodeResult,
  Project,
  ProjectStates,
  ProjectStatus,
  RunsResponse,
  WorkflowSettings,
  WorkspaceChanges,
  EngineInfo,
  EngineState,
} from "./types";

const BASE = "/api";

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const resp = await fetch(BASE + path, {
    headers: { "Content-Type": "application/json" },
    ...init,
  });
  if (!resp.ok) {
    let message = `${resp.status} ${resp.statusText}`;
    try {
      const body = await resp.json();
      if (body?.error) message = body.error;
    } catch {
      /* not JSON */
    }
    throw new Error(message);
  }
  if (resp.status === 204) return undefined as T;
  const text = await resp.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

const json = (body: unknown): RequestInit => ({
  method: "POST",
  body: JSON.stringify(body),
});

export const api = {
  getConfig: () => request<AppConfig>("/config"),
  saveConfig: (config: AppConfig) =>
    request<void>("/config", { method: "PUT", body: JSON.stringify(config) }),
  detectEngine: () => request<EngineInfo>("/engine"),
  homeDir: () => request<{ home: string }>("/home").then((value) => value.home),
  addProject: (name: string, workflowPath: string, port: number) =>
    request<Project>("/projects/import", json({ name, workflow_path: workflowPath, port })),
  createProject: (input: NewProjectInput) => request<CreateProjectResult>("/projects", json(input)),
  previewProject: (input: NewProjectInput) =>
    request<string>("/projects/preview", json(input)),
  listModels: () => request<ModelsInfo>("/models"),
  readWorkspaceRoot: (projectId: string) =>
    request<string>(`/projects/${projectId}/workspace-root`),
  readWorkflowSettings: (projectId: string) =>
    request<WorkflowSettings>(`/projects/${projectId}/settings`),
  writeWorkflowSettings: (projectId: string, settings: WorkflowSettings) =>
    request<string>(`/projects/${projectId}/settings`, {
      method: "PUT",
      body: JSON.stringify(settings),
    }),
  readProjectModel: (projectId: string) =>
    request<string>(`/projects/${projectId}/model`),
  writeProjectModel: (projectId: string, model: string) =>
    request<void>(`/projects/${projectId}/model`, {
      method: "PUT",
      body: JSON.stringify({ model }),
    }),
  updateProject: (project: Project) =>
    request<void>(`/projects/${project.id}`, { method: "PUT", body: JSON.stringify(project) }),
  removeProject: (projectId: string) =>
    request<void>(`/projects/${projectId}`, { method: "DELETE" }),
  startProject: (projectId: string) =>
    request<number>(`/projects/${projectId}/start`, { method: "POST" }),
  stopProject: (projectId: string) =>
    request<void>(`/projects/${projectId}/stop`, { method: "POST" }),
  restartProject: (projectId: string) =>
    request<number>(`/projects/${projectId}/restart`, { method: "POST" }),
  getStatus: (projectId: string) =>
    request<ProjectStatus>(`/projects/${projectId}/status`),
  getState: (projectId: string) => request<EngineState>(`/projects/${projectId}/state`),
  getRuns: (projectId: string, limit = 30) =>
    request<RunsResponse>(`/projects/${projectId}/runs?limit=${limit}`),
  getLogs: (projectId: string, limit = 800) =>
    request<LogLine[]>(`/projects/${projectId}/logs?limit=${limit}`),
  openUrl: (url: string) => {
    window.open(url, "_blank", "noopener");
    return Promise.resolve();
  },
  testDingTalk: () => request<string>("/dingtalk/test", { method: "POST" }),
  relayInfo: async () => {
    const cfg = await request<AppConfig>("/config");
    return { port: cfg.relay_port, running: false };
  },
  setAutostart: () => Promise.resolve(),
  draftIssue: (projectId: string, text: string, kind: string) =>
    request<IssueDraft>(`/projects/${projectId}/issues/draft`, json({ text, kind })),
  createIssue: (
    projectId: string,
    title: string,
    body: string,
    kind: string,
    imagePaths: string[],
  ) =>
    request<CreatedIssue>(
      `/projects/${projectId}/issues`,
      json({ title, body, kind, image_paths: imagePaths }),
    ),
  projectStates: (projectId: string) =>
    request<ProjectStates>(`/projects/${projectId}/states`),
  setIssueState: (projectId: string, issueIdentifier: string, target: string) =>
    request<void>(
      `/projects/${projectId}/issues/state`,
      json({ identifier: issueIdentifier, target }),
    ),
  issueStates: (projectId: string, identifiers: string[]) =>
    request<IssueStates>(
      `/projects/${projectId}/issues/states?ids=${encodeURIComponent(identifiers.join(","))}`,
    ),
  workspaceChanges: (projectId: string, issueIdentifier: string) =>
    request<WorkspaceChanges>(
      `/projects/${projectId}/changes?identifier=${encodeURIComponent(issueIdentifier)}`,
    ),
  commitAndPush: (projectId: string, issueIdentifier: string, message: string) =>
    request<CommitResult>(
      `/projects/${projectId}/commit`,
      json({ identifier: issueIdentifier, message }),
    ),
  openInOpenCode: (projectId: string, issueIdentifier: string) =>
    request<OpenInOpenCodeResult>(
      `/projects/${projectId}/opencode?identifier=${encodeURIComponent(issueIdentifier)}`,
    ),
  uploadImages: async (projectId: string, files: File[]) => {
    const form = new FormData();
    for (const file of files) form.append("file", file);
    const resp = await fetch(`${BASE}/projects/${projectId}/upload`, {
      method: "POST",
      body: form,
    });
    if (!resp.ok) throw new Error(`上传失败：${resp.status}`);
    const body = (await resp.json()) as { paths: string[] };
    return body.paths;
  },
};

export type { WorkflowSettings };
