use dcode_core::{Approval, Approver, Config, ResolvedModel};
use dcode_sdk::{Session, SessionBuilder};
use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::sys::{jint, jlong, jstring};
use jni::{JNIEnv, JavaVM};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::runtime::Runtime;

mod server;
mod server_auth;
mod updater;
mod voice_call;

static NEXT_SESSION_ID: AtomicI64 = AtomicI64::new(1);
static SESSIONS: OnceLock<Mutex<HashMap<i64, Arc<Mutex<NativeSession>>>>> = OnceLock::new();
static VOICE_CALL: OnceLock<Mutex<voice_call::VoiceCallController>> = OnceLock::new();

struct NativeSession {
    runtime: Runtime,
    session: Session,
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
        let vm = env.get_java_vm()?;
        let activity = env.new_global_ref(activity)?;
        let config = Config {
            model,
            base_url,
            api_key,
            workspace,
            protocol,
            vision_model,
            auto_approve: false,
            sandbox_commands: false,
            persist_sessions: true,
            ..Config::default()
        };
        let approver = Arc::new(AndroidApprover {
            vm: Arc::new(vm),
            activity,
        });
        let session = SessionBuilder::new(config).approver(approver).open()?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let id = NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed);
        sessions()
            .lock()
            .map_err(|_| anyhow::anyhow!("Android session registry lock was poisoned"))?
            .insert(id, Arc::new(Mutex::new(NativeSession { runtime, session })));
        Ok(id)
    })();

    match result {
        Ok(id) => id,
        Err(error) => {
            let _ = env.throw_new("java/lang/IllegalStateException", error_string(error));
            0
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_dikaofcx_dcode_DcodeBridge_nativePrompt(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    session_id: jlong,
    prompt: JString<'_>,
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
                let NativeSession { runtime, session } = &mut *native;
                runtime
                    .block_on(session.prompt(&prompt))
                    .unwrap_or_else(|error| error_string(error))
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
        Ok(Some(manifest)) => into_java_string(
            &mut env,
            serde_json::json!({"available": true, "manifest": manifest}).to_string(),
        ),
        Ok(None) => into_java_string(&mut env, "{\"available\":false}"),
        Err(error) => into_java_string(
            &mut env,
            serde_json::json!({"available": false, "error": error_string(error)}).to_string(),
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
