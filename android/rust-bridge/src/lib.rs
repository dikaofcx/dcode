use anyhow::Context;
use dcode_core::{AgentEvent, Approval, Approver, Config, ResolvedModel};
use dcode_sdk::{Session, SessionBuilder};
use dcode_tools::{ShellResult, ShellRunner};
use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::sys::{jint, jlong, jstring};
use jni::{JNIEnv, JavaVM};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;

mod server;
mod server_auth;
mod termux_broker;
mod updater;
mod voice_call;

static NEXT_SESSION_ID: AtomicI64 = AtomicI64::new(1);
static SESSIONS: OnceLock<Mutex<HashMap<i64, Arc<Mutex<NativeSession>>>>> = OnceLock::new();
static VOICE_CALL: OnceLock<Mutex<voice_call::VoiceCallController>> = OnceLock::new();
static PROJECT_SEARCH_CACHE: OnceLock<Mutex<Option<ProjectSearchCache>>> = OnceLock::new();

struct ProjectSearchCache {
    root: PathBuf,
    index: dcode_index::WorkspaceIndex,
    refreshed_at: Instant,
}

struct NativeSession {
    runtime: Runtime,
    session: Session,
    _router_registration: WorkspaceRouterRegistration,
}

struct WorkspaceRouterRegistration {
    owner: i64,
}

impl Drop for WorkspaceRouterRegistration {
    fn drop(&mut self) {
        let _ = dcode_tools::unregister_workspace_shell_runner(self.owner);
        let _ = dcode_rpc::unregister_workspace_process_spawner(self.owner);
    }
}

struct TermuxShellRunner {
    vm: Arc<JavaVM>,
    activity: GlobalRef,
}

impl ShellRunner for TermuxShellRunner {
    fn run(
        &self,
        workspace: &Path,
        script: &str,
        timeout: Duration,
    ) -> anyhow::Result<ShellResult> {
        let mut env = self.vm.attach_current_thread()?;
        let command = env.new_string(script)?;
        let command_object: JObject<'_> = command.into();
        let directory = env.new_string(workspace.to_string_lossy().as_ref())?;
        let directory_object: JObject<'_> = directory.into();
        let timeout_ms = timeout.as_millis().min(i64::MAX as u128) as jlong;
        let response = env
            .call_method(
                self.activity.as_obj(),
                "runTermuxCommand",
                "(Ljava/lang/String;Ljava/lang/String;J)Ljava/lang/String;",
                &[
                    JValue::Object(&command_object),
                    JValue::Object(&directory_object),
                    JValue::Long(timeout_ms),
                ],
            )?
            .l()?;
        let response = JString::from(response);
        let response = env.get_string(&response)?.to_string_lossy().into_owned();
        let value: serde_json::Value = serde_json::from_str(&response)?;
        Ok(ShellResult {
            exit_code: value
                .get("exit_code")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1) as i32,
            stdout: value
                .get("stdout")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_owned(),
            stderr: value
                .get("stderr")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_owned(),
        })
    }
}

struct RejectUnregisteredShellRunner;

impl ShellRunner for RejectUnregisteredShellRunner {
    fn run(
        &self,
        workspace: &Path,
        _script: &str,
        _timeout: Duration,
    ) -> anyhow::Result<ShellResult> {
        Err(anyhow::anyhow!(
            "Termux shell backend is not registered for workspace {}",
            workspace.display()
        ))
    }
}

struct RejectUnregisteredProcessSpawner;

#[async_trait::async_trait]
impl dcode_rpc::ProcessSpawner for RejectUnregisteredProcessSpawner {
    async fn spawn(
        &self,
        _program: &str,
        _args: &[String],
        _env: &HashMap<String, String>,
        cwd: &Path,
        _mode: dcode_rpc::ProcessMode,
    ) -> anyhow::Result<dcode_rpc::SpawnedProcess> {
        Err(anyhow::anyhow!(
            "Termux process backend is not registered for workspace {}",
            cwd.display()
        ))
    }
}

fn android_status_for_agent_event(event: &AgentEvent) -> Option<&'static str> {
    match event {
        AgentEvent::Step(_) => Some("next_step"),
        AgentEvent::ToolStart { name, .. } => Some(match name.as_str() {
            "read_file" | "list_files" | "search_files" | "grep" | "glob" => "reading_files",
            "run_command" | "run_tests" => "running_command",
            "write_file" | "edit_file" | "apply_patch" => "updating_files",
            _ => "using_tool",
        }),
        AgentEvent::ToolEnd { .. } => Some("next_step"),
        AgentEvent::Delta(_) => Some("responding"),
        AgentEvent::ApprovalRequired { .. } => Some("approval_required"),
        _ => None,
    }
}

fn notify_android_status(env: &mut JNIEnv<'_>, activity: &JObject<'_>, code: &str) {
    let Ok(status) = env.new_string(code) else {
        return;
    };
    let status_object: JObject<'_> = status.into();
    let _ = env.call_method(
        activity,
        "onAgentStatus",
        "(Ljava/lang/String;)V",
        &[JValue::Object(&status_object)],
    );
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}

struct AndroidApprover {
    vm: Arc<JavaVM>,
    activity: GlobalRef,
}

impl AndroidApprover {
    fn ask_on_attached_thread(vm: Arc<JavaVM>, activity: GlobalRef, description: String) -> bool {
        let Ok(mut env) = vm.attach_current_thread() else {
            return false;
        };
        let Ok(text) = env.new_string(description) else {
            return false;
        };
        env.call_method(
            activity.as_obj(),
            "requestApproval",
            "(Ljava/lang/String;)Z",
            &[JValue::Object(&text)],
        )
        .and_then(|value| value.z())
        .unwrap_or(false)
    }

    async fn ask(&self, description: &str) -> bool {
        let vm = self.vm.clone();
        let activity = self.activity.clone();
        let description = description.to_owned();
        tokio::task::spawn_blocking(move || Self::ask_on_attached_thread(vm, activity, description))
            .await
            .unwrap_or(false)
    }
}

#[async_trait::async_trait]
impl Approver for AndroidApprover {
    async fn approve(&self, description: &str) -> bool {
        self.ask(description).await
    }

    async fn approve_choice(&self, description: &str) -> Approval {
        if self.ask(description).await {
            Approval::Once
        } else {
            Approval::Deny
        }
    }

    async fn approve_command(&self, description: &str, _key: Option<&str>) -> Approval {
        if self.ask(description).await {
            Approval::Once
        } else {
            Approval::Deny
        }
    }
}

fn sessions() -> &'static Mutex<HashMap<i64, Arc<Mutex<NativeSession>>>> {
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn java_string(env: &mut JNIEnv<'_>, value: &JString<'_>) -> anyhow::Result<String> {
    Ok(env.get_string(value)?.to_string_lossy().into_owned())
}

fn into_java_string(env: &mut JNIEnv<'_>, value: impl Into<String>) -> jstring {
    env.new_string(value.into())
        .map(|string| string.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

fn error_string(error: impl std::fmt::Display) -> String {
    format!("Dcode error: {error:#}")
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeCreateSession(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    workspace: JString<'_>,
    model: JString<'_>,
    base_url: JString<'_>,
    api_key: JString<'_>,
    protocol: JString<'_>,
    vision_model: JString<'_>,
    activity: JObject<'_>,
) -> jlong {
    let mut registration_owner = None;
    let result = (|| -> anyhow::Result<i64> {
        let workspace = PathBuf::from(java_string(&mut env, &workspace)?);
        let model = java_string(&mut env, &model)?;
        let base_url = java_string(&mut env, &base_url)?;
        let api_key = java_string(&mut env, &api_key)?;
        let protocol = java_string(&mut env, &protocol)?
            .trim()
            .to_ascii_lowercase();
        let vision_model_name = java_string(&mut env, &vision_model)?.trim().to_owned();
        let vision_model = if vision_model_name.is_empty() {
            None
        } else {
            Some(ResolvedModel {
                model: vision_model_name,
                provider: None,
                base_url: None,
                api_key: Some(api_key.clone()),
                protocol: Some(protocol.clone()),
            })
        };
        std::fs::create_dir_all(&workspace)?;
        let vm = Arc::new(env.get_java_vm()?);
        let activity = env.new_global_ref(activity)?;
        let config = Config {
            model,
            base_url,
            api_key,
            workspace: workspace.clone(),
            protocol,
            vision_model,
            auto_approve: false,
            sandbox_commands: false,
            persist_sessions: true,
            ..Config::default()
        };
        dcode_tools::set_shell_runner(Some(Arc::new(RejectUnregisteredShellRunner)));
        dcode_rpc::set_process_spawner(Some(Arc::new(RejectUnregisteredProcessSpawner)));
        let id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);
        registration_owner = Some(id);
        dcode_tools::register_workspace_shell_runner(
            &workspace,
            id,
            Arc::new(TermuxShellRunner {
                vm: vm.clone(),
                activity: activity.clone(),
            }),
        )?;
        dcode_rpc::register_workspace_process_spawner(
            &workspace,
            id,
            Arc::new(termux_broker::TermuxBrokerSpawner::new(
                vm.clone(),
                activity.clone(),
                workspace.clone(),
            )),
        )?;
        let approver = Arc::new(AndroidApprover { vm, activity });
        let session = SessionBuilder::new(config).approver(approver).open()?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        sessions()
            .lock()
            .map_err(|_| anyhow::anyhow!("Android session registry lock was poisoned"))?
            .insert(
                id,
                Arc::new(Mutex::new(NativeSession {
                    runtime,
                    session,
                    _router_registration: WorkspaceRouterRegistration { owner: id },
                })),
            );
        Ok(id)
    })();

    match result {
        Ok(id) => id,
        Err(error) => {
            if let Some(owner) = registration_owner {
                let _ = dcode_tools::unregister_workspace_shell_runner(owner);
                let _ = dcode_rpc::unregister_workspace_process_spawner(owner);
            }
            let _ = env.throw_new("java/lang/IllegalStateException", error_string(error));
            0
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeSaveProjectProviderSettings(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    workspace: JString<'_>,
    model: JString<'_>,
    base_url: JString<'_>,
    protocol: JString<'_>,
    vision_model: JString<'_>,
) -> jstring {
    let result = (|| -> anyhow::Result<()> {
        let workspace = PathBuf::from(java_string(&mut env, &workspace)?);
        let vision_model = java_string(&mut env, &vision_model)?;
        let settings = dcode_core::shared_provider::ProjectProviderSettings {
            model: java_string(&mut env, &model)?.trim().to_owned(),
            base_url: java_string(&mut env, &base_url)?.trim().to_owned(),
            protocol: java_string(&mut env, &protocol)?
                .trim()
                .to_ascii_lowercase(),
            vision_model: (!vision_model.trim().is_empty()).then(|| vision_model.trim().to_owned()),
        };
        dcode_core::shared_provider::save_project_provider_settings(&workspace, &settings)
    })();
    match result {
        Ok(()) => into_java_string(&mut env, r#"{"ok":true}"#),
        Err(error) => into_java_string(
            &mut env,
            serde_json::json!({"ok": false, "error": format!("{error:#}")}).to_string(),
        ),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeLoadProjectProviderSettings(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    workspace: JString<'_>,
) -> jstring {
    let result = (|| -> anyhow::Result<_> {
        let workspace = PathBuf::from(java_string(&mut env, &workspace)?);
        dcode_core::shared_provider::load_project_provider_settings(&workspace)
    })();
    match result {
        Ok(settings) => into_java_string(
            &mut env,
            serde_json::json!({"ok": true, "settings": settings}).to_string(),
        ),
        Err(error) => into_java_string(
            &mut env,
            serde_json::json!({"ok": false, "error": format!("{error:#}")}).to_string(),
        ),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativePrompt(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    session_id: jlong,
    prompt: JString<'_>,
    activity: JObject<'_>,
) -> jstring {
    let prompt = match java_string(&mut env, &prompt) {
        Ok(prompt) => prompt,
        Err(error) => return into_java_string(&mut env, error_string(error)),
    };

    let native = match sessions().lock() {
        Ok(sessions) => sessions.get(&session_id).cloned(),
        Err(_) => {
            return into_java_string(
                &mut env,
                "Dcode error: Android session registry lock was poisoned",
            );
        }
    };
    let response = match native {
        Some(native) => match native.lock() {
            Ok(mut native) => {
                let NativeSession {
                    runtime, session, ..
                } = &mut *native;
                let (event_tx, mut event_rx) = tokio::sync::mpsc::unbounded_channel();
                runtime.block_on(async {
                    let prompt_future = session.prompt_with_events(&prompt, &event_tx);
                    tokio::pin!(prompt_future);
                    loop {
                        tokio::select! {
                            result = &mut prompt_future => {
                                return result.unwrap_or_else(|error| error_string(error));
                            }
                            event = event_rx.recv() => {
                                if let Some(event) = event {
                                    if let Some(code) = android_status_for_agent_event(&event) {
                                        notify_android_status(&mut env, &activity, code);
                                    }
                                }
                            }
                        }
                    }
                })
            }
            Err(_) => "Dcode error: Android session lock was poisoned".to_owned(),
        },
        None => "Dcode error: session is no longer available".to_owned(),
    };
    into_java_string(&mut env, response)
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeCloseSession(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    session_id: jlong,
) {
    if let Ok(mut sessions) = sessions().lock() {
        sessions.remove(&session_id);
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeVoiceCallTransition(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    event: jint,
) -> jint {
    let state = VOICE_CALL.get_or_init(|| Mutex::new(voice_call::VoiceCallController::default()));
    match state.lock() {
        Ok(mut call) => call.transition(event),
        Err(_) => voice_call::PHASE_ENDED,
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeVoiceCallNoMatchRetryDelayMs(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jlong {
    let state = VOICE_CALL.get_or_init(|| Mutex::new(voice_call::VoiceCallController::default()));
    match state.lock() {
        Ok(mut call) => call
            .next_no_match_retry_delay_ms()
            .map(|delay| delay as jlong)
            .unwrap_or(-1),
        Err(_) => -1,
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeResumeSession(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    session_id: jlong,
    saved_session_id: JString<'_>,
) -> jstring {
    let saved_session_id = match java_string(&mut env, &saved_session_id) {
        Ok(value) => value,
        Err(error) => return into_java_string(&mut env, error_string(error)),
    };
    if saved_session_id.is_empty()
        || saved_session_id.contains('/')
        || saved_session_id.contains('\\')
    {
        return into_java_string(&mut env, "Dcode error: invalid saved session ID");
    }
    let native = sessions()
        .lock()
        .ok()
        .and_then(|items| items.get(&session_id).cloned());
    let text = match native {
        Some(native) => match native.lock() {
            Ok(mut native) => match native.session.slash(&format!("/resume {saved_session_id}")) {
                dcode_sdk::CommandOutcome::Handled(text) => text,
                _ => "Dcode error: resume command was not handled".to_owned(),
            },
            Err(_) => "Dcode error: Android session lock was poisoned".to_owned(),
        },
        None => "Dcode error: session is no longer available".to_owned(),
    };
    into_java_string(&mut env, text)
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeListSessions(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    workspace: JString<'_>,
) -> jstring {
    let result = (|| -> anyhow::Result<String> {
        let workspace = PathBuf::from(java_string(&mut env, &workspace)?);
        Ok(server::session_list_json(&workspace))
    })();
    match result {
        Ok(value) => into_java_string(&mut env, value),
        Err(error) => into_java_string(&mut env, error_string(error)),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeSearchProject(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    workspace: JString<'_>,
    query: JString<'_>,
    limit: jint,
) -> jstring {
    let result = (|| -> anyhow::Result<String> {
        let workspace = PathBuf::from(java_string(&mut env, &workspace)?).canonicalize()?;
        if !workspace.is_dir() {
            anyhow::bail!("Project search root is not a directory");
        }
        let query = java_string(&mut env, &query)?;
        let query = query.trim();
        let query_length = query.chars().count();
        if query_length > 256 {
            anyhow::bail!("Project search is limited to 256 characters");
        }
        if query_length < 2 {
            return Ok("[]".to_owned());
        }

        let shared = PROJECT_SEARCH_CACHE.get_or_init(|| Mutex::new(None));
        let mut cache = shared
            .lock()
            .map_err(|_| anyhow::anyhow!("Android Project search index lock was poisoned"))?;
        let refresh = cache.as_ref().map_or(true, |current| {
            current.root != workspace || current.refreshed_at.elapsed() >= Duration::from_secs(2)
        });
        if refresh {
            if let Some(current) = cache.as_mut().filter(|current| current.root == workspace) {
                current.index.refresh()?;
                current.refreshed_at = Instant::now();
            } else {
                let mut index = dcode_index::WorkspaceIndex::new(&workspace);
                index.refresh()?;
                *cache = Some(ProjectSearchCache {
                    root: workspace.clone(),
                    index,
                    refreshed_at: Instant::now(),
                });
            }
        }
        let hits = cache
            .as_ref()
            .map(|current| current.index.search(query, limit.clamp(1, 30) as usize))
            .unwrap_or_default();
        serde_json::to_string(&hits).context("serialize Project search results")
    })();
    match result {
        Ok(value) => into_java_string(&mut env, value),
        Err(error) => into_java_string(&mut env, error_string(error)),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeRenameSavedSession(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    session_id: jlong,
    workspace: JString<'_>,
    old_id: JString<'_>,
    new_id: JString<'_>,
) -> jstring {
    let result = (|| -> anyhow::Result<String> {
        let workspace = PathBuf::from(java_string(&mut env, &workspace)?);
        let old_id = java_string(&mut env, &old_id)?;
        let new_id = java_string(&mut env, &new_id)?;
        let active = sessions()
            .lock()
            .map_err(|_| anyhow::anyhow!("Android session list lock was poisoned"))?
            .get(&session_id)
            .cloned();
        if let Some(active) = active {
            let mut active = active
                .lock()
                .map_err(|_| anyhow::anyhow!("Android session lock was poisoned"))?;
            if active.session.session_id() == old_id.as_str() {
                let message = match active.session.slash(&format!("/rename {new_id}")) {
                    dcode_sdk::CommandOutcome::Handled(message) => message,
                    _ => "rename command was not handled".to_owned(),
                };
                if message.starts_with("renamed session to ") {
                    return Ok(message);
                }
                return Err(anyhow::anyhow!(message));
            }
        }
        server::rename_saved_session(&workspace, &old_id, &new_id)?;
        Ok("Session renamed.".to_owned())
    })();
    match result {
        Ok(value) => into_java_string(&mut env, value),
        Err(error) => into_java_string(&mut env, format!("Dcode error: {error}")),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeDeleteSavedSession(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    workspace: JString<'_>,
    saved_id: JString<'_>,
) -> jstring {
    let result = (|| -> anyhow::Result<String> {
        let workspace = PathBuf::from(java_string(&mut env, &workspace)?);
        let saved_id = java_string(&mut env, &saved_id)?;
        server::delete_saved_session(&workspace, &saved_id)?;
        Ok("Session deleted.".to_owned())
    })();
    match result {
        Ok(value) => into_java_string(&mut env, value),
        Err(error) => into_java_string(&mut env, format!("Dcode error: {error}")),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeStartServer(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    workspace: JString<'_>,
    requested_port: jint,
    password: JString<'_>,
) -> jstring {
    let result = (|| -> anyhow::Result<String> {
        let workspace = PathBuf::from(java_string(&mut env, &workspace)?);
        let requested_port = u16::try_from(requested_port)
            .map_err(|_| anyhow::anyhow!("port must be between 0 and 65535"))?;
        let password = java_string(&mut env, &password)?;
        let port = server::start_server(
            &workspace,
            requested_port,
            if password.is_empty() {
                None
            } else {
                Some(&password)
            },
        )?;
        Ok(serde_json::json!({"ok": true, "host": "127.0.0.1", "port": port}).to_string())
    })();
    match result {
        Ok(value) => into_java_string(&mut env, value),
        Err(error) => into_java_string(
            &mut env,
            serde_json::json!({"ok": false, "error": error_string(error)}).to_string(),
        ),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeStopServer(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) {
    server::stop_server();
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeServerStatus(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jstring {
    into_java_string(&mut env, server::server_status_json())
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeServerLogs(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jstring {
    into_java_string(&mut env, server::server_logs_json())
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeSetServerPassword(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    password: JString<'_>,
) -> jstring {
    let result = java_string(&mut env, &password)
        .map_err(|error| anyhow::anyhow!(error_string(error)))
        .and_then(|value| {
            server::set_server_password(if value.is_empty() { None } else { Some(&value) })
        });
    match result {
        Ok(()) => into_java_string(&mut env, "{\"ok\":true}"),
        Err(error) => into_java_string(
            &mut env,
            serde_json::json!({"ok": false, "error": error_string(error)}).to_string(),
        ),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeStartTunnel(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
) -> jstring {
    match server::start_tunnel() {
        Ok(url) => into_java_string(
            &mut env,
            serde_json::json!({"ok": true, "url": url}).to_string(),
        ),
        Err(error) => into_java_string(
            &mut env,
            serde_json::json!({"ok": false, "error": error_string(error)}).to_string(),
        ),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeStopTunnel(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
) {
    server::stop_tunnel();
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeCreatePairingCode(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    password: JString<'_>,
) -> jstring {
    let result = java_string(&mut env, &password)
        .map_err(|error| anyhow::anyhow!(error_string(error)))
        .and_then(|value| server::create_pairing_code(&value));
    match result {
        Ok(code) => into_java_string(
            &mut env,
            serde_json::json!({"ok": true, "code": code, "expires_in": 300}).to_string(),
        ),
        Err(error) => into_java_string(
            &mut env,
            serde_json::json!({"ok": false, "error": error_string(error)}).to_string(),
        ),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeCheckUpdate(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    installed_version_code: jint,
    api_level: jint,
) -> jstring {
    let result = u32::try_from(installed_version_code)
        .map_err(|_| anyhow::anyhow!("installed version code must be positive"))
        .and_then(|version| {
            u32::try_from(api_level)
                .map_err(|_| anyhow::anyhow!("invalid Android API level"))
                .and_then(|api| updater::check_update(version, api))
        });
    match result {
        Ok(updater::UpdateCheck::Available(manifest)) => into_java_string(
            &mut env,
            serde_json::json!({"status": "update_available", "available": true, "manifest": manifest}).to_string(),
        ),
        Ok(updater::UpdateCheck::UpToDate) => into_java_string(
            &mut env,
            "{\"status\":\"up_to_date\",\"available\":false}",
        ),
        Ok(updater::UpdateCheck::Incompatible) => into_java_string(
            &mut env,
            "{\"status\":\"incompatible\",\"available\":false}",
        ),
        Err(error) => into_java_string(
            &mut env,
            serde_json::json!({"status": "error", "available": false, "error": error_string(error)}).to_string(),
        ),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativeDownloadUpdate(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    manifest_json: JString<'_>,
    cache_dir: JString<'_>,
) -> jstring {
    let result = (|| -> anyhow::Result<String> {
        let manifest_json = java_string(&mut env, &manifest_json)?;
        let cache_dir = Path::new(&java_string(&mut env, &cache_dir)?).to_path_buf();
        let manifest: updater::UpdateManifest = serde_json::from_str(&manifest_json)?;
        let path = updater::download_update(&manifest, &cache_dir)?;
        Ok(serde_json::json!({"ok": true, "path": path.to_string_lossy()}).to_string())
    })();
    match result {
        Ok(value) => into_java_string(&mut env, value),
        Err(error) => into_java_string(
            &mut env,
            serde_json::json!({"ok": false, "error": error_string(error)}).to_string(),
        ),
    }
}

#[cfg(test)]
mod android_status_tests {
    use super::*;

    #[test]
    fn agent_event_statuses_are_static_and_do_not_forward_payloads() {
        let read = AgentEvent::ToolStart {
            name: "read_file".into(),
            args: r#"{"path":"private/secret.txt"}"#.into(),
        };
        assert_eq!(android_status_for_agent_event(&read), Some("reading_files"));

        let response = AgentEvent::Delta("sensitive generated text".into());
        assert_eq!(
            android_status_for_agent_event(&response),
            Some("responding")
        );

        let notice = AgentEvent::Notice("private notice payload".into());
        assert_eq!(android_status_for_agent_event(&notice), None);
    }
}
