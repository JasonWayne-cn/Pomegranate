import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  PptTemplateCatalog,
  PptTemplateInstallInput,
  PptTemplateInstallResult,
  PptTemplatePreview,
  PptTemplateReconcileReport,
  PptUserTemplate,
  PptxTemplateCreateInput,
  PptxTemplateCreateResult,
  PptxTemplateProgress,
} from "@/types/pptTemplate";

/** 制作模板进度事件名（与 Rust 侧保持一致）。 */
export const PPTX_TEMPLATE_PROGRESS_EVENT = "ppt-template-import://progress";

export const pptTemplateApi = {
  inspect: (path: string) =>
    invoke<PptTemplatePreview[]>("ppt_template_inspect", { path }),
  install: (input: PptTemplateInstallInput) =>
    invoke<PptTemplateInstallResult>("ppt_template_install", { input }),
  list: () => invoke<PptUserTemplate[]>("ppt_template_list"),
  catalog: () => invoke<PptTemplateCatalog>("ppt_template_catalog"),
  preview: (id: string) => invoke<string>("ppt_template_preview", { id }),
  rename: (id: string, displayName: string, description?: string | null) =>
    invoke<void>("ppt_template_rename", { id, displayName, description }),
  setEnabled: (id: string, enabled: boolean) =>
    invoke<void>("ppt_template_set_enabled", { id, enabled }),
  remove: (id: string) => invoke<boolean>("ppt_template_delete", { id }),
  verify: (id: string) => invoke<boolean>("ppt_template_verify", { id }),
  exportPack: (id: string, target: string) =>
    invoke<string>("ppt_template_export", { id, target }),
  reconcile: () =>
    invoke<PptTemplateReconcileReport>("ppt_template_reconcile"),
  /** 从 PPTX 制作模板（耗时任务，进度通过事件推送）。 */
  createFromPptx: (input: PptxTemplateCreateInput) =>
    invoke<PptxTemplateCreateResult>("ppt_template_create_from_pptx", {
      input,
    }),
  /** 取消正在进行的制作作业。 */
  cancelCreate: (jobId: string) =>
    invoke<boolean>("ppt_template_cancel_create", { jobId }),
  /** 监听制作进度；返回取消监听函数。 */
  onCreateProgress: (handler: (payload: PptxTemplateProgress) => void) =>
    listen<PptxTemplateProgress>(PPTX_TEMPLATE_PROGRESS_EVENT, (event) =>
      handler(event.payload),
    ),
};
