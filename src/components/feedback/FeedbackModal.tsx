import { useEffect, useState } from "react";
import {
  Alert,
  Button,
  Form,
  Input,
  Modal,
  Result,
  Segmented,
  Space,
  Switch,
  Typography,
  message,
} from "antd";
import { Bug, Send } from "lucide-react";
import { feedbackApi, systemApi } from "@/lib/api";
import type {
  FeedbackChannels,
  FeedbackInput,
  FeedbackKind,
  SystemInfo,
} from "@/types";

const { Text } = Typography;

interface FeedbackFormValues {
  kind: FeedbackKind;
  title: string;
  body: string;
  contact?: string;
}

interface FeedbackModalProps {
  open: boolean;
  onClose: () => void;
}

const KIND_OPTIONS: { label: string; value: FeedbackKind }[] = [
  { label: "Bug 报告", value: "bug" },
  { label: "功能建议", value: "feature" },
  { label: "其他", value: "other" },
];

/** 只包含版本 / 系统 / 架构，不附带数据目录等可能含个人信息的内容 */
function buildEnvInfo(info: SystemInfo | null): string {
  return [
    `应用版本：v${info?.appVersion ?? "未知"}`,
    `操作系统：${info?.os ?? "未知"}`,
    `CPU 架构：${info?.arch ?? "未知"}`,
  ].join("\n");
}

/**
 * 问题反馈弹窗：填写后经 Rust 代理发送到开发者钉钉群。
 *
 * 可选「附加诊断信息」：提交前读取版本 / 系统与日志尾部，
 * 作为文本直接内嵌到消息里发送（钉钉自定义机器人不支持文件上传）。
 */
export function FeedbackModal({ open, onClose }: FeedbackModalProps) {
  const [form] = Form.useForm<FeedbackFormValues>();
  const [channels, setChannels] = useState<FeedbackChannels | null>(null);
  const [info, setInfo] = useState<SystemInfo | null>(null);
  const [attachEnv, setAttachEnv] = useState(true);
  const [attachDiagnostics, setAttachDiagnostics] = useState(false);
  const [sending, setSending] = useState(false);
  const [sent, setSent] = useState(false);

  async function loadChannels() {
    try {
      setChannels(await feedbackApi.getChannels());
    } catch {
      /* 渠道状态失败不阻塞反馈填写 */
    }
  }

  useEffect(() => {
    if (!open) return;
    setSent(false);
    setAttachDiagnostics(false);
    void loadChannels();
    systemApi
      .getSystemInfo()
      .then(setInfo)
      .catch(() => {});
  }, [open]);

  /** 校验表单并组装提交载荷 */
  async function collectInput(): Promise<FeedbackInput> {
    const values = await form.validateFields();
    return {
      kind: values.kind,
      title: values.title.trim(),
      body: values.body.trim(),
      contact: values.contact?.trim() || undefined,
      envInfo: attachEnv ? buildEnvInfo(info) : undefined,
    };
  }

  async function handleSend() {
    let input: FeedbackInput;
    try {
      input = await collectInput();
    } catch {
      return;
    }
    if (!channels?.dingtalk) {
      message.warning("反馈通道尚未就绪，请稍后再试");
      return;
    }

    if (attachDiagnostics) {
      try {
        // 摘要已包含版本 / 系统，直接替换 envInfo，避免重复
        input.envInfo = await systemApi.getDiagnosticsSummary();
      } catch (e) {
        message.warning(`诊断信息读取失败，将只发送运行环境：${e}`);
      }
    }

    setSending(true);
    try {
      await feedbackApi.submitDingtalk(input);
      setSent(true);
    } catch (e) {
      message.error(String(e));
    } finally {
      setSending(false);
    }
  }

  const channelReady = Boolean(channels?.dingtalk);

  return (
    <Modal
      title={
        <span className="flex items-center gap-2">
          <Bug size={16} />
          问题反馈
        </span>
      }
      open={open}
      onCancel={onClose}
      footer={null}
      width={680}
      destroyOnHidden
      styles={{ body: { maxHeight: "calc(100vh - 200px)", overflowY: "auto" } }}
    >
      {sent ? (
        <Result
          status="success"
          title="反馈已发送"
          subTitle="开发者会在钉钉群看到你的反馈，感谢支持！"
          extra={[
            <Button
              key="again"
              onClick={() => {
                setSent(false);
                form.resetFields();
              }}
            >
              继续反馈
            </Button>,
            <Button key="close" type="primary" onClick={onClose}>
              关闭
            </Button>,
          ]}
        />
      ) : (
        <div className="flex flex-col gap-4">
          {channelReady ? (
            <Alert
              type="info"
              showIcon
              message="反馈将发送到开发者钉钉群"
              description="无需任何配置。提交内容包含你填写的标题、描述、联系方式，以及勾选附加的运行环境与诊断信息。诊断信息可能含本机路径片段，请确认后再发送。"
            />
          ) : (
            <Alert
              type="warning"
              showIcon
              message="反馈通道尚未就绪"
              description="当前版本未配置反馈接收通道，请稍后再试或联系开发者。"
            />
          )}

          <Form
            form={form}
            layout="vertical"
            initialValues={{ kind: "bug" }}
            requiredMark={false}
          >
            <Form.Item name="kind" label="反馈类型" rules={[{ required: true }]}>
              <Segmented options={KIND_OPTIONS} />
            </Form.Item>
            <Form.Item
              label="标题"
              name="title"
              rules={[
                { required: true, message: "请填写问题标题" },
                { max: 100, message: "标题最多 100 字" },
              ]}
            >
              <Input
                placeholder="例如：同步到 WebDAV 时提示 401"
                maxLength={100}
                showCount
              />
            </Form.Item>
            <Form.Item
              label="详细描述"
              name="body"
              rules={[
                { required: true, message: "请描述遇到的问题或建议" },
                { max: 5000, message: "描述最多 5000 字" },
              ]}
            >
              <Input.TextArea
                rows={7}
                maxLength={5000}
                showCount
                placeholder={
                  "遇到 Bug 时请尽量描述：\n1. 做了什么操作\n2. 期望的结果\n3. 实际看到的结果\n4. 是否可稳定复现"
                }
              />
            </Form.Item>
            <Form.Item label="联系方式（可选）" name="contact">
              <Input
                placeholder="QQ / 微信 / 邮箱，方便进一步沟通"
                maxLength={200}
              />
            </Form.Item>
          </Form>

          <div className="flex items-center gap-6 flex-wrap">
            <Space size="small">
              <Switch size="small" checked={attachEnv} onChange={setAttachEnv} />
              <Text style={{ fontSize: 13 }}>附加运行环境</Text>
              <Text type="secondary" style={{ fontSize: 12 }}>
                （版本 / 系统 / 架构）
              </Text>
            </Space>
            <Space size="small">
              <Switch
                size="small"
                checked={attachDiagnostics}
                onChange={setAttachDiagnostics}
              />
              <Text style={{ fontSize: 13 }}>附加诊断信息</Text>
              <Text type="secondary" style={{ fontSize: 12 }}>
                （版本 / 系统 + 最近日志，随消息直接发送）
              </Text>
            </Space>
          </div>

          <div
            className="flex items-center justify-between gap-2 flex-wrap"
            style={{ borderTop: "1px solid var(--kb-border)", paddingTop: 12 }}
          >
            <Text type="secondary" style={{ fontSize: 12 }}>
              提交后即时发送到开发者钉钉群
            </Text>
            <Button
              type="primary"
              icon={<Send size={14} />}
              loading={sending}
              disabled={!channelReady}
              onClick={handleSend}
            >
              发送反馈
            </Button>
          </div>
        </div>
      )}
    </Modal>
  );
}
