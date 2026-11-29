use dcode_core::{Approval, Approver, Config};
use dcode_sdk::{Session, SessionBuilder};
use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::sys::{jlong, jstring};
use jni::{JNIEnv, JavaVM};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::runtime::Runtime;

static NEXT_SESSION_ID: AtomicI64 = AtomicI64::new(1);
static SESSIONS: OnceLock<Mutex<HashMap<i64, Arc<Mutex<NativeSession>>>>> = OnceLock::new();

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
    activity: JObject<'_>,
) -> jlong {
    let result = (|| -> anyhow::Result<i64> {
        let workspace = PathBuf::from(java_string(&mut env, &workspace)?);
        let model = java_string(&mut env, &model)?;
        let base_url = java_string(&mut env, &base_url)?;
        let api_key = java_string(&mut env, &api_key)?;
        std::fs::create_dir_all(&workspace)?;
        let vm = env.get_java_vm()?;
        let activity = env.new_global_ref(activity)?;
        let config = Config {
            model,
            base_url,
            api_key,
            workspace,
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
