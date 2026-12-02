import { useEffect, useState } from "react";
import {
  Button,
  Card,
  Collapse,
  Form,
  Input,
  Tag,
  Typography,
  message,
} from "antd";
import { MessageSquare, Send } from "lucide-react";
import { feedbackApi } from "@/lib/api";
import type { DingTalkConfig } from "@/types";
import { FeedbackModal } from "./FeedbackModal";

const { Paragraph, Text } = Typography;

interface DingTalkFormValues {
  webhook: string;
  secret?: string;
}

/**
 * 设置页「问题反馈」卡片：说明 + 打开反馈弹窗。
 *
 * 钉钉通道配置放在折叠面板里，普通用户无需关心；
 * 开发者可在此填写 Webhook / 加签密钥（也可构建时用环境变量注入）。
 */
export function FeedbackSection() {
  const [open, setOpen] = useState(false);
  const [dingtalk, setDingtalk] = useState<DingTalkConfig | null>(null);
  const [saving, setSaving] = useState(false);
  const [form] = Form.useForm<DingTalkFormValues>();

  async function loadDingtalk() {
    try {
      setDingtalk(await feedbackApi.getDingtalkConfig());
    } catch {
      /* 配置读取失败不影响反馈本身 */
    }
  }

  useEffect(() => {
    void loadDingtalk();
  }, []);

  async function handleSaveDingtalk() {
    let values: DingTalkFormValues;
    try {
      values = await form.validateFields();
    } catch {
      return;
    }
    setSaving(true);
    try {
      await feedbackApi.saveDingtalk(values.webhook.trim(), values.secret?.trim() ?? "");
      form.resetFields();
      await loadDingtalk();
      message.success("钉钉通道已保存");
    } catch (e) {
      message.error(String(e));
    } finally {
      setSaving(false);
    }
  }

  async function handleClearDingtalk() {
    setSaving(true);
    try {
      await feedbackApi.clearDingtalk();
      await loadDingtalk();
      message.success("钉钉通道已清除");
    } catch (e) {
      message.error(String(e));
    } finally {
      setSaving(false);
    }
  }

  return (
    <Card
      id="settings-feedback"
      title={
        <span className="flex items-center gap-2">
          <MessageSquare size={16} />
          问题反馈
        </span>
      }
    >
      <Paragraph type="secondary" style={{ fontSize: 13, marginBottom: 12 }}>
        遇到 Bug 或有功能建议？可以发送到开发者钉钉群，支持自动附带应用版本、
        系统信息与诊断包。
      </Paragraph>
      <Button type="primary" onClick={() => setOpen(true)}>
        反馈问题
      </Button>

      <Collapse
        ghost
        className="mt-3"
        items={[
          {
            key: "dingtalk",
            label: (
              <span className="flex items-center gap-2" style={{ fontSize: 13 }}>
                <Send size={14} />
                钉钉群通道（开发者配置）
                {dingtalk?.configured ? (
                  <Tag color="green">已配置</Tag>
                ) : (
                  <Tag>未配置</Tag>
                )}
              </span>
            ),
            children: (
              <div className="flex flex-col gap-2">
                <Text type="secondary" style={{ fontSize: 12 }}>
                  普通用户无需配置。开发者可在构建时通过环境变量
                  POMEGRANATE_DINGTALK_WEBHOOK / POMEGRANATE_DINGTALK_SECRET 注入，
                  或在此保存到本机（加密存储）。
                </Text>
                {dingtalk?.configured && (
                  <Text style={{ fontSize: 12 }}>
                    当前：{dingtalk.webhookMasked}
                    {dingtalk.hasSecret ? "（已加签）" : "（未加签）"}
                  </Text>
                )}
                <Form form={form} layout="vertical" requiredMark={false}>
                  <Form.Item
                    name="webhook"
                    label="Webhook URL"
                    rules={[{ required: true, message: "请填写钉钉 Webhook 地址" }]}
                  >
                    <Input
                      placeholder="https://oapi.dingtalk.com/robot/send?access_token=..."
                      autoComplete="off"
                    />
                  </Form.Item>
                  <Form.Item name="secret" label="加签密钥（关键词模式可留空）">
                    <Input.Password
                      placeholder="SEC..."
                      autoComplete="off"
                    />
                  </Form.Item>
                </Form>
                <div className="flex items-center gap-2 flex-wrap">
                  <Button type="primary" size="small" loading={saving} onClick={handleSaveDingtalk}>
                    保存
                  </Button>
                  <Button size="small" danger loading={saving} onClick={handleClearDingtalk}>
                    清除
                  </Button>
                </div>
              </div>
            ),
          },
        ]}
      />

      <FeedbackModal open={open} onClose={() => setOpen(false)} />
    </Card>
  );
}
