import { useEffect, useState, type ReactNode } from "react";
import {
  Alert,
  Button,
  Card,
  Space,
  Switch,
  Table,
  Tag,
  Typography,
  message,
  theme as antdTheme,
} from "antd";
import type { TableColumnsType } from "antd";
import { Globe } from "lucide-react";
import { configApi, webReachApi } from "@/lib/api";
import type {
  WebReachChannelList,
  WebReachChannelSpec,
  WebReachProbeResult,
} from "@/types";

const { Text } = Typography;

/** 与 Rust 侧 `services::web_reach::ENABLED_KEY` 保持一致 */
const ENABLED_KEY = "web_reach_enabled";

function parseEnabled(raw: string | null | undefined): boolean {
  return ["1", "true", "on", "yes"].includes(
    (raw ?? "").trim().toLowerCase(),
  );
}

/**
 * 互联网渠道（Agent-Reach 零依赖原生版）配置。
 *
 * 默认关闭；开启后 AI 可通过 `web_reach` / `list_web_channels` 只读访问
 * GitHub、V2EX、B 站、YouTube、雪球行情与公开网页，无需安装任何外部工具。
 */
export function WebReachSection() {
  const { token } = antdTheme.useToken();
  const [enabled, setEnabled] = useState(false);
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [data, setData] = useState<WebReachChannelList | null>(null);
  const [probing, setProbing] = useState<string | null>(null);
  const [probeResults, setProbeResults] = useState<
    Record<string, WebReachProbeResult>
  >({});

  async function refresh() {
    try {
      const [saved, list] = await Promise.all([
        configApi.get(ENABLED_KEY) as Promise<string | null>,
        webReachApi.listChannels(),
      ]);
      setEnabled(parseEnabled(saved));
      setData(list);
    } catch (e) {
      message.error(`加载互联网渠道配置失败：${e}`);
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void refresh();
  }, []);

  async function handleToggle(checked: boolean) {
    setSaving(true);
    try {
      await configApi.set(ENABLED_KEY, checked ? "1" : "0");
      setEnabled(checked);
      message.success(
        checked
          ? "已开启互联网渠道（只读公开渠道）"
          : "已关闭互联网渠道",
      );
    } catch (e) {
      message.error(`保存失败：${e}`);
    } finally {
      setSaving(false);
    }
  }

  async function handleProbe(channel: string) {
    setProbing(channel);
    try {
      const result = await webReachApi.probe(channel);
      setProbeResults((prev) => ({ ...prev, [channel]: result }));
      if (result.ok) {
        message.success(`${channel} 检测通过`);
      } else {
        message.warning(`${channel} 检测有失败项，请查看错误提示`);
      }
    } catch (e) {
      message.error(`检测失败：${e}`);
    } finally {
      setProbing(null);
    }
  }

  function renderStatus(ch: WebReachChannelSpec) {
    const tags: ReactNode[] = [];
    if (!enabled) {
      tags.push(<Tag key="off">总开关未开启</Tag>);
    }
    if (!ch.prerequisites_met) {
      tags.push(
        <Tag key="prereq" color="orange">
          {ch.unavailable_reason ?? "前置条件未满足"}
        </Tag>,
      );
    }
    if (ch.cooldown_remaining_seconds != null) {
      tags.push(
        <Tag key="cooldown" color="red">
          限流冷却中（约 {ch.cooldown_remaining_seconds}s）
        </Tag>,
      );
    }
    if (
      enabled &&
      ch.prerequisites_met &&
      ch.cooldown_remaining_seconds == null
    ) {
      tags.push(
        <Tag key="ok" color="green">
          可用
        </Tag>,
      );
    }
    return <Space size={4} wrap>{tags}</Space>;
  }

  function renderActions(ch: WebReachChannelSpec) {
    return (
      <Space direction="vertical" size={4} style={{ width: "100%" }}>
        {ch.actions.map((action) => (
          <div key={action.name}>
            <Text strong>{action.name}</Text>{" "}
            <Text type="secondary">{action.help}</Text>
            <div>
              <Text type="secondary" style={{ fontSize: 12 }}>
                参数：
                {action.params.length === 0
                  ? "无"
                  : action.params
                      .map((p) => {
                        const def =
                          p.default !== null && p.default !== undefined
                            ? `，默认 ${String(p.default)}`
                            : "";
                        return `${p.name}${p.required ? "" : "（可选）"}${def}`;
                      })
                      .join("；")}
              </Text>
            </div>
          </div>
        ))}
      </Space>
    );
  }

  function renderProbe(ch: WebReachChannelSpec) {
    const result = probeResults[ch.name];
    return (
      <div>
        <Button
          size="small"
          loading={probing === ch.name}
          disabled={loading || probing !== null}
          onClick={() => void handleProbe(ch.name)}
        >
          检测
        </Button>
        {result && (
          <div style={{ marginTop: 8 }}>
            {result.results.map((row) => (
              <div key={row.action} style={{ fontSize: 12, marginBottom: 4 }}>
                <Tag
                  color={row.ok ? "green" : "red"}
                  style={{ marginRight: 4 }}
                >
                  {row.ok ? "PASS" : "FAIL"}
                </Tag>
                <span>{row.action}</span>
                {row.backend ? <span> [{row.backend}]</span> : null}
                {typeof row.elapsed_ms === "number" ? (
                  <span> {row.elapsed_ms}ms</span>
                ) : null}
                {row.error ? (
                  <div>
                    <Text type="danger">
                      {row.error.code}: {row.error.message}
                    </Text>
                    <div>
                      <Text type="secondary">{row.error.hint}</Text>
                    </div>
                  </div>
                ) : null}
              </div>
            ))}
          </div>
        )}
      </div>
    );
  }

  const columns: TableColumnsType<WebReachChannelSpec> = [
    {
      title: "渠道",
      dataIndex: "name",
      width: 220,
      render: (_: unknown, ch: WebReachChannelSpec) => (
        <div>
          <div>
            <Text strong>{ch.name}</Text>{" "}
            <Tag style={{ marginLeft: 4 }}>{ch.level}</Tag>
          </div>
          <Text type="secondary" style={{ fontSize: 12 }}>
            {ch.description}
          </Text>
          {ch.note ? (
            <div>
              <Text type="secondary" style={{ fontSize: 12 }}>
                {ch.note}
              </Text>
            </div>
          ) : null}
        </div>
      ),
    },
    {
      title: "动作与参数",
      key: "actions",
      render: (_: unknown, ch: WebReachChannelSpec) => renderActions(ch),
    },
    {
      title: "状态",
      key: "status",
      width: 190,
      render: (_: unknown, ch: WebReachChannelSpec) => renderStatus(ch),
    },
    {
      title: "检测",
      key: "probe",
      width: 260,
      render: (_: unknown, ch: WebReachChannelSpec) => renderProbe(ch),
    },
  ];

  return (
    <Card
      id="settings-web-reach"
      size="small"
      className="mb-4"
      title={
        <span className="flex items-center gap-2">
          <Globe size={16} style={{ color: token.colorPrimary }} />
          互联网渠道（Agent-Reach 零依赖版）
        </span>
      }
      extra={
        <Space size={8}>
          <Button
            size="small"
            disabled={loading}
            onClick={() => {
              setLoading(true);
              void refresh();
            }}
          >
            刷新
          </Button>
          <Text>启用</Text>
          <Switch
            checked={enabled}
            loading={saving || loading}
            onChange={(checked) => void handleToggle(checked)}
          />
        </Space>
      }
    >
      <Alert
        type="info"
        showIcon
        className="mb-3"
        message="默认关闭，开启后 AI 可只读访问公开互联网平台"
        description={
          <span>
            面向 AI 工具 <code>web_reach</code> / <code>list_web_channels</code>：
            按渠道与动作读取 GitHub、V2EX、B 站、YouTube、雪球行情与公开网页，
            <b>无需安装 Python / Node / Chrome / ffmpeg 等任何外部工具</b>。
            首期不包含需要登录的渠道（小红书、X、Reddit、Boss、领英等）以及 B
            站字幕、雪球社区热帖与语音转写。外部内容均视为不可信数据，仅作资料引用；
            <code>web</code> 渠道复用「网络检索」配置，未启用网络检索时不可用。
          </span>
        }
      />
      {data && !data.web_search_enabled ? (
        <Alert
          type="warning"
          showIcon
          className="mb-3"
          message="网络检索未启用：web 渠道当前不可用"
          description="如需搜索/读取任意网页，请先在上方「网络检索」里选择检索服务并填写 API Key。其他平台渠道不受影响。"
        />
      ) : null}
      <Table<WebReachChannelSpec>
        rowKey="name"
        size="small"
        pagination={false}
        loading={loading}
        dataSource={data?.channels ?? []}
        columns={columns}
      />
    </Card>
  );
}
