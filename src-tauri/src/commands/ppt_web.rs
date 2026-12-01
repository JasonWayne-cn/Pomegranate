//! 网页演示脚本（P0）命令。

use tauri::State;

use crate::services::ppt_web::{
    PptWebService, WebAudioResult, WebDeckMeta, WebTtsVoice, WebVideoResult,
};
use crate::state::AppState;

/// 从当前大纲派生 script/outline 等网页演示产物。
#[tauri::command]
pub fn ppt_web_prepare(
    state: State<'_, AppState>,
    job_id: String,
    source: Option<String>,
) -> Result<WebDeckMeta, String> {
    PptWebService::prepare(&state.db, &job_id, source).map_err(Into::into)
}

/// 读取已生成的网页演示元信息（重启后恢复界面状态）。
#[tauri::command]
pub fn ppt_web_meta(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<Option<WebDeckMeta>, String> {
    PptWebService::read_meta(&state.db, &job_id).map_err(Into::into)
}

/// 受控读取 `project/web/` 下的文本资产。
#[tauri::command]
pub fn ppt_web_read_asset(
    state: State<'_, AppState>,
    job_id: String,
    file: String,
) -> Result<String, String> {
    PptWebService::read_asset(&state.db, &job_id, &file).map_err(Into::into)
}

fn video_cancel_map() -> &'static std::sync::Mutex<
    std::collections::HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>,
> {
    static MAP: std::sync::OnceLock<
        std::sync::Mutex<
            std::collections::HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>,
        >,
    > = std::sync::OnceLock::new();
    MAP.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// 按 step 渲染网页并合成 mp4 视频（方案 B）。
#[tauri::command]
pub async fn ppt_web_export_video(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    job_id: String,
    export_dir: Option<String>,
    source: Option<String>,
) -> Result<WebVideoResult, String> {
    let db = state.db.clone();
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancel_key = job_id.clone();
    if let Ok(mut map) = video_cancel_map().lock() {
        map.insert(job_id.clone(), cancel.clone());
    }
    let result = tauri::async_runtime::spawn_blocking(move || {
        PptWebService::export_video(
            &db,
            &job_id,
            export_dir.as_deref(),
            Some(&app),
            &cancel,
            source,
        )
    })
    .await
    .map_err(|error| error.to_string())?;
    if let Ok(mut map) = video_cancel_map().lock() {
        map.remove(&cancel_key);
    }
    result.map_err(Into::into)
}

/// 取消正在进行的视频导出。
#[tauri::command]
pub fn ppt_web_cancel_video(job_id: String) -> Result<(), String> {
    if let Ok(map) = video_cancel_map().lock() {
        if let Some(flag) = map.get(&job_id) {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
    Ok(())
}

fn audio_cancel_map() -> &'static std::sync::Mutex<
    std::collections::HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>,
> {
    static MAP: std::sync::OnceLock<
        std::sync::Mutex<
            std::collections::HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>,
        >,
    > = std::sync::OnceLock::new();
    MAP.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn audio_pause_map() -> &'static std::sync::Mutex<
    std::collections::HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>,
> {
    static MAP: std::sync::OnceLock<
        std::sync::Mutex<
            std::collections::HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>,
        >,
    > = std::sync::OnceLock::new();
    MAP.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// 按 step 合成口播音频（本地 SAPI / 在线 Edge 神经语音；支持暂停与取消）。
#[tauri::command]
pub async fn ppt_web_synthesize_audio(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    job_id: String,
    voice: Option<String>,
    rate: Option<i32>,
) -> Result<WebAudioResult, String> {
    let db = state.db.clone();
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let pause = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let key = job_id.clone();
    if let Ok(mut map) = audio_cancel_map().lock() {
        map.insert(job_id.clone(), cancel.clone());
    }
    if let Ok(mut map) = audio_pause_map().lock() {
        map.insert(job_id.clone(), pause.clone());
    }
    let result = tauri::async_runtime::spawn_blocking(move || {
        PptWebService::synthesize_audio(&db, &job_id, voice, rate, Some(&app), &cancel, &pause)
    })
    .await
    .map_err(|error| error.to_string())?;
    if let Ok(mut map) = audio_cancel_map().lock() {
        map.remove(&key);
    }
    if let Ok(mut map) = audio_pause_map().lock() {
        map.remove(&key);
    }
    result.map_err(Into::into)
}

/// 取消正在进行的口播音频合成。
#[tauri::command]
pub fn ppt_web_cancel_audio(job_id: String) -> Result<(), String> {
    if let Ok(map) = audio_cancel_map().lock() {
        if let Some(flag) = map.get(&job_id) {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
    Ok(())
}

/// 暂停口播音频合成（在当前步完成后生效）。
#[tauri::command]
pub fn ppt_web_pause_audio(job_id: String) -> Result<(), String> {
    if let Ok(map) = audio_pause_map().lock() {
        if let Some(flag) = map.get(&job_id) {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
    Ok(())
}

/// 继续口播音频合成。
#[tauri::command]
pub fn ppt_web_resume_audio(job_id: String) -> Result<(), String> {
    if let Ok(map) = audio_pause_map().lock() {
        if let Some(flag) = map.get(&job_id) {
            flag.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }
    Ok(())
}

/// 枚举系统 TTS 音色。
#[tauri::command]
pub fn ppt_web_tts_voices() -> Result<Vec<WebTtsVoice>, String> {
    PptWebService::tts_voices().map_err(Into::into)
}

/// 保存音色与语速到作业选项。
#[tauri::command]
pub fn ppt_web_set_tts_config(
    state: State<'_, AppState>,
    job_id: String,
    voice: Option<String>,
    rate: Option<i32>,
) -> Result<(), String> {
    PptWebService::set_tts_config(&state.db, &job_id, voice, rate).map_err(Into::into)
}
