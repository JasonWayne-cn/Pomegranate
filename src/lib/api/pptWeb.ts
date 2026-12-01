import { invoke } from "@tauri-apps/api/core";
import type {
  WebAudioResult,
  WebDeckMeta,
  WebTtsVoice,
  WebVideoResult,
} from "@/types/extension";

/** 网页演示脚本：派生三件套、主题、React 工程与预览。 */
export const pptWebApi = {
  prepare: (
    jobId: string,
    source: "auto" | "formal" | "preview" = "auto",
  ) => invoke<WebDeckMeta>("ppt_web_prepare", { jobId, source }),
  /** 读取已生成的网页演示元信息；未生成时为 null。 */
  getMeta: (jobId: string) =>
    invoke<WebDeckMeta | null>("ppt_web_meta", { jobId }),
  /** 读取 project/web/ 下的文本资产（文件名来自 WebDeckFiles）。 */
  readAsset: (jobId: string, file: string) =>
    invoke<string>("ppt_web_read_asset", { jobId, file }),
  /** 按 step 合成口播音频（Windows 系统 TTS）。 */
  synthesizeAudio: (jobId: string, voice?: string | null, rate?: number | null) =>
    invoke<WebAudioResult>("ppt_web_synthesize_audio", {
      jobId,
      voice: voice ?? null,
      rate: rate ?? null,
    }),
  /** 取消口播音频合成。 */
  cancelAudio: (jobId: string) =>
    invoke<void>("ppt_web_cancel_audio", { jobId }),
  /** 暂停口播音频合成（当前步完成后生效）。 */
  pauseAudio: (jobId: string) =>
    invoke<void>("ppt_web_pause_audio", { jobId }),
  /** 继续口播音频合成。 */
  resumeAudio: (jobId: string) =>
    invoke<void>("ppt_web_resume_audio", { jobId }),
  /** 枚举系统 TTS 音色。 */
  ttsVoices: () => invoke<WebTtsVoice[]>("ppt_web_tts_voices"),
  /** 保存音色与语速。 */
  setTtsConfig: (jobId: string, voice?: string | null, rate?: number | null) =>
    invoke<void>("ppt_web_set_tts_config", {
      jobId,
      voice: voice ?? null,
      rate: rate ?? null,
    }),
  /** 方案 B：逐帧渲染网页并合成 mp4。 */
  exportVideo: (
    jobId: string,
    exportDir?: string | null,
    source: "auto" | "formal" | "preview" = "auto",
  ) =>
    invoke<WebVideoResult>("ppt_web_export_video", {
      jobId,
      exportDir: exportDir ?? null,
      source,
    }),
  cancelVideo: (jobId: string) =>
    invoke<void>("ppt_web_cancel_video", { jobId }),
};
