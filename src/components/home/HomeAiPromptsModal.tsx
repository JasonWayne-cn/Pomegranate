import { useEffect, useState, type CSSProperties } from "react";
import { App as AntdApp, Button, Input, Modal, Switch, theme as antdTheme } from "antd";
import { GripVertical, Plus, RotateCcw, Trash2 } from "lucide-react";
import {
  DndContext,
  closestCenter,
  PointerSensor,
  useSensor,
  useSensors,
  type DragEndEvent,
} from "@dnd-kit/core";
import {
  SortableContext,
  arrayMove,
  useSortable,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import {
  DEFAULT_HOME_AI_SUGGESTIONS,
  useHomeAiPromptsStore,
  type HomeAiSuggestion,
} from "@/store/homeAiPrompts";

function newId(): string {
  try {
    return globalThis.crypto.randomUUID();
  } catch {
    return `prompt-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
  }
}

/** 可拖拽排序的单行 */
function SortablePromptRow({
  item,
  isFirst,
  borderColor,
  onUpdate,
  onRemove,
}: {
  item: HomeAiSuggestion;
  isFirst: boolean;
  borderColor: string;
  onUpdate: (id: string, patch: Partial<HomeAiSuggestion>) => void;
  onRemove: (id: string) => void;
}) {
  const {
    attributes,
    listeners,
    setNodeRef,
    transform,
    transition,
    isDragging,
  } = useSortable({ id: item.id });

  const style: CSSProperties = {
    transform: CSS.Transform.toString(transform),
    transition,
    ...(isDragging
      ? { position: "relative" as const, zIndex: 10, opacity: 0.85 }
      : {}),
  };

  return (
    <div
      ref={setNodeRef}
      style={{
        ...style,
        borderTop: isFirst ? undefined : `1px solid ${borderColor}`,
      }}
      className="flex items-start gap-2 py-2"
    >
      <button
        type="button"
        className="inline-flex items-center justify-center w-6 h-6 rounded hover:bg-black/5 dark:hover:bg-white/10 text-gray-400 cursor-grab active:cursor-grabbing shrink-0"
        style={{ marginTop: 2, touchAction: "none", padding: 0, border: "none", background: "transparent" }}
        aria-label="拖动排序"
        title="拖动排序"
        {...attributes}
        {...listeners}
      >
        <GripVertical size={14} />
      </button>
      <div className="flex-1 min-w-0 flex flex-col gap-1">
        <Input
          size="small"
          value={item.label}
          maxLength={40}
          placeholder="显示文案，例如：总结我这周写的内容"
          onChange={(e) => onUpdate(item.id, { label: e.target.value })}
        />
        <Input
          size="small"
          value={item.prompt}
          maxLength={500}
          placeholder="实际提问（留空则直接发送显示文案）"
          onChange={(e) => onUpdate(item.id, { prompt: e.target.value })}
        />
      </div>
      <Switch
        size="small"
        checked={item.enabled}
        title={item.enabled ? "已启用" : "已停用"}
        onChange={(checked) => onUpdate(item.id, { enabled: checked })}
      />
      <Button
        size="small"
        type="text"
        danger
        icon={<Trash2 size={14} />}
        aria-label="删除"
        title="删除"
        onClick={() => onRemove(item.id)}
      />
    </div>
  );
}

/** 首页「AI 助手」自定义推荐提示配置弹窗 */
export function HomeAiPromptsModal({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const { message } = AntdApp.useApp();
  const { token } = antdTheme.useToken();
  const suggestions = useHomeAiPromptsStore((s) => s.suggestions);
  const setSuggestions = useHomeAiPromptsStore((s) => s.setSuggestions);
  const [draft, setDraft] = useState<HomeAiSuggestion[]>([]);
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 5 } }),
  );

  useEffect(() => {
    if (open) setDraft(suggestions.map((s) => ({ ...s })));
  }, [open, suggestions]);

  function update(id: string, patch: Partial<HomeAiSuggestion>) {
    setDraft((prev) => prev.map((s) => (s.id === id ? { ...s, ...patch } : s)));
  }

  function add() {
    setDraft((prev) => [
      ...prev,
      { id: newId(), label: "", prompt: "", enabled: true },
    ]);
  }

  function remove(id: string) {
    setDraft((prev) => prev.filter((s) => s.id !== id));
  }

  function handleDragEnd(event: DragEndEvent) {
    const { active, over } = event;
    if (!over || active.id === over.id) return;
    setDraft((prev) => {
      const oldIndex = prev.findIndex((s) => s.id === active.id);
      const newIndex = prev.findIndex((s) => s.id === over.id);
      if (oldIndex === -1 || newIndex === -1) return prev;
      return arrayMove(prev, oldIndex, newIndex);
    });
  }

  function restoreDefaults() {
    setDraft(DEFAULT_HOME_AI_SUGGESTIONS.map((s) => ({ ...s })));
  }

  function handleSave() {
    const cleaned = draft
      .map((s) => ({ ...s, label: s.label.trim(), prompt: s.prompt.trim() }))
      .filter((s) => s.label.length > 0);
    setSuggestions(cleaned);
    message.success("已保存自定义提示");
    onClose();
  }

  return (
    <Modal
      open={open}
      title="自定义 AI 提示"
      width={680}
      onCancel={onClose}
      destroyOnHidden
      footer={
        <div className="flex items-center justify-between">
          <Button
            type="text"
            size="small"
            icon={<RotateCcw size={13} />}
            onClick={restoreDefaults}
          >
            恢复默认
          </Button>
          <span className="flex items-center gap-2">
            <Button onClick={onClose}>取消</Button>
            <Button type="primary" onClick={handleSave}>
              保存
            </Button>
          </span>
        </div>
      }
    >
      <div className="flex items-center justify-between gap-2 mb-2">
        <span style={{ fontSize: 12, color: token.colorTextTertiary }}>
          「显示文案」是按钮文字；「实际提问」留空时直接发送显示文案。拖动左侧手柄可调整顺序，关闭开关可隐藏该提示。
        </span>
        <Button size="small" icon={<Plus size={13} />} onClick={add}>
          新增提示
        </Button>
      </div>
      {draft.length === 0 ? (
        <div
          className="text-center py-6"
          style={{ fontSize: 12, color: token.colorTextTertiary }}
        >
          还没有提示，点击「新增提示」添加
        </div>
      ) : (
        <DndContext
          sensors={sensors}
          collisionDetection={closestCenter}
          onDragEnd={handleDragEnd}
        >
          <SortableContext
            items={draft.map((s) => s.id)}
            strategy={verticalListSortingStrategy}
          >
            <div style={{ maxHeight: 380, overflowY: "auto" }}>
              {draft.map((item, index) => (
                <SortablePromptRow
                  key={item.id}
                  item={item}
                  isFirst={index === 0}
                  borderColor={token.colorBorderSecondary}
                  onUpdate={update}
                  onRemove={remove}
                />
              ))}
            </div>
          </SortableContext>
        </DndContext>
      )}
    </Modal>
  );
}
