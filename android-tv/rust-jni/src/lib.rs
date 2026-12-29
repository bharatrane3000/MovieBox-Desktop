use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::OnceLock;

use jni::JNIEnv;
use jni::objects::{JClass, JString};
use jni::sys::{JNI_TRUE, jboolean, jstring};
use moviebox_tui::config::AndroidPaths;

static SERVER_RESULT: OnceLock<Result<String, String>> = OnceLock::new();

fn read_jstring(env: &mut JNIEnv, input: &JString) -> Result<String, String> {
    env.get_string(input)
        .map(|s| s.into())
        .map_err(|e| format!("JNI string read error: {e}"))
}

fn format_panic(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        format!("Native engine panic: {s}")
    } else if let Some(s) = payload.downcast_ref::<String>() {
        format!("Native engine panic: {s}")
    } else {
        "Native engine panicked unexpectedly".to_string()
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_moviebox_tv_NativeServer_startServer<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    ui_dir: JString<'local>,
    config_dir: JString<'local>,
    data_dir: JString<'local>,
    cache_dir: JString<'local>,
    download_dir: JString<'local>,
    is_tv: jboolean,
) -> jstring {
    let ui = match read_jstring(&mut env, &ui_dir) {
        Ok(s) => PathBuf::from(s),
        Err(e) => return new_jstring(&mut env, &format!("ERR:{e}")),
    };
    let cfg = match read_jstring(&mut env, &config_dir) {
        Ok(s) => PathBuf::from(s),
        Err(e) => return new_jstring(&mut env, &format!("ERR:{e}")),
    };
    let data = match read_jstring(&mut env, &data_dir) {
        Ok(s) => PathBuf::from(s),
        Err(e) => return new_jstring(&mut env, &format!("ERR:{e}")),
    };
    let cache = match read_jstring(&mut env, &cache_dir) {
        Ok(s) => PathBuf::from(s),
        Err(e) => return new_jstring(&mut env, &format!("ERR:{e}")),
    };
    let dl = match read_jstring(&mut env, &download_dir) {
        Ok(s) => PathBuf::from(s),
        Err(e) => return new_jstring(&mut env, &format!("ERR:{e}")),
    };

    let result = SERVER_RESULT.get_or_init(|| {
        let paths = AndroidPaths {
            config_dir: cfg,
            data_dir: data,
            cache_dir: cache,
            download_dir: dl,
            is_tv: is_tv == JNI_TRUE,
        };
        match catch_unwind(AssertUnwindSafe(|| {
            moviebox_tui::desktop_server::start_embedded_server_blocking(ui, paths)
        })) {
            Ok(inner) => inner,
            Err(panic_payload) => Err(format_panic(panic_payload)),
        }
    });

    let payload = match result {
        Ok(url) => url.clone(),
        Err(err) => format!("ERR:{err}"),
    };
    new_jstring(&mut env, &payload)
}

fn new_jstring(env: &mut JNIEnv, s: &str) -> jstring {
    env.new_string(s)
        .map(|js| js.into_raw())
        .unwrap_or(std::ptr::null_mut())
}
