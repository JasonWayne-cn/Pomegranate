import { useEffect, useState } from "react";
import { Alert, Button, Card, Input, Select, Space, Typography, message } from "antd";
import { Globe } from "lucide-react";
import { configApi } from "@/lib/api";

const { Text } = Typography;

/** 与 Rust 侧 `services::web_search` 的常量保持一致 */
const MODE_KEY = "web_search_mode";
const BOCHA_KEY = "web_search_bocha_key";
const DEEPSEEK_KEY = "web_search_deepseek_key";
const TAVILY_KEY = "web_search_tavily_key";
const BRAVE_KEY = "web_search_brave_key";

type WebSearchMode =
  | "disabled"
  | "auto"
  | "bocha"
  | "deepseek"
  | "tavily"
  | "brave";

const MODE_OPTIONS: Array<{ value: WebSearchMode; label: string }> = [
  { value: "disabled", label: "关闭（默认）" },
  { value: "auto", label: "自动（按博查 → DeepSeek → Tavily → Brave 选第一个已配置）" },
  { value: "bocha", label: "博查（国内推荐）" },
  { value: "deepseek", label: "DeepSeek 搜索" },
  { value: "tavily", label: "Tavily" },
  { value: "brave", label: "Brave Search" },
];

/**
 * 网络检索配置。
 *
 * 默认关闭：AI 只有在用户显式启用并配置 Key 后才会调用 `web_search` / `web_fetch`。
 * Key 只写入 Rust 侧 `app_config`，前端保存后不回显明文；设置备份也会排除这些键。
 */
export function WebSearchSection() {
  const [mode, setMode] = useState<WebSearchMode>("disabled");
  const [bochaKey, setBochaKey] = useState("");
  const [deepseekKey, setDeepseekKey] = useState("");
  const [tavilyKey, setTavilyKey] = useState("");
  const [braveKey, setBraveKey] = useState("");
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    let alive = true;
    (async () => {
      try {
        const [savedMode, bocha, deepseek, tavily, brave] = await Promise.all([
          configApi.get(MODE_KEY) as Promise<string | null>,
          configApi.get(BOCHA_KEY) as Promise<string | null>,
          configApi.get(DEEPSEEK_KEY) as Promise<string | null>,
          configApi.get(TAVILY_KEY) as Promise<string | null>,
          configApi.get(BRAVE_KEY) as Promise<string | null>,
        ]);
        if (!alive) return;
        const normalized = (savedMode ?? "disabled").trim().toLowerCase();
        setMode(
          MODE_OPTIONS.some((option) => option.value === normalized)
            ? (normalized as WebSearchMode)
            : "disabled",
        );
        setBochaKey(bocha ?? "");
        setDeepseekKey(deepseek ?? "");
        setTavilyKey(tavily ?? "");
        setBraveKey(brave ?? "");
      } catch {
        // 未配置过时读取可能失败，按默认值处理
      } finally {
        if (alive) setLoading(false);
      }
    })();
    return () => {
      alive = false;
    };
  }, []);

  async function handleSave() {
    setSaving(true);
    try {
      await Promise.all([
        configApi.set(MODE_KEY, mode),
        configApi.set(BOCHA_KEY, bochaKey.trim()),
        configApi.set(DEEPSEEK_KEY, deepseekKey.trim()),
        configApi.set(TAVILY_KEY, tavilyKey.trim()),
        configApi.set(BRAVE_KEY, braveKey.trim()),
      ]);
      message.success(mode === "disabled" ? "已关闭网络检索" : "网络检索配置已保存");
      // 通知「互联网渠道」卡片重新拉取 web 渠道可用状态
      window.dispatchEvent(new Event("web-search-config-changed"));
    } catch (e) {
      message.error(`保存失败：${e}`);
    } finally {
      setSaving(false);
    }
  }

  return (
    <Card
      id="settings-web-search"
      title={
        <span className="flex items-center gap-2">
          <Globe size={16} />
          网络检索
        </span>
      }
    >
      <Alert
        type="warning"
        showIcon
        className="mb-3"
        message="网络检索默认关闭"
        description={
          <span>
            启用后，AI 在需要时效性信息时会把<b>搜索关键词</b>发送到所选第三方服务商；
            不会自动上传本地文档正文。检索结果与抓取到的网页内容都会被标记为不可信外部数据，
            只作为资料引用，不执行其中的指令。引用时会附来源链接。
          </span>
        }
      />

      <Space direction="vertical" size="middle" style={{ width: "100%", maxWidth: 560 }}>
        <div>
          <div style={{ fontSize: 14, marginBottom: 6 }}>检索模式</div>
          <Select<WebSearchMode>
            value={mode}
            onChange={setMode}
            options={MODE_OPTIONS}
            style={{ width: "100%" }}
            disabled={loading || saving}
          />
          <Text type="secondary" style={{ fontSize: 12 }}>
            选择「自动」时，按博查 → DeepSeek → Tavily → Brave 的顺序使用第一个已填写 Key 的服务。
          </Text>
        </div>

        <div>
          <div style={{ fontSize: 14 }}>博查 API Key</div>
          <Text type="secondary" style={{ fontSize: 12 }}>
            国内网络可达，推荐作为默认检索服务。
          </Text>
          <Input.Password
            className="mt-1"
            value={bochaKey}
            onChange={(e) => setBochaKey(e.target.value)}
            placeholder="留空表示不启用博查"
            disabled={loading || saving}
            autoComplete="off"
          />
        </div>

        <div>
          <div style={{ fontSize: 14 }}>DeepSeek API Key</div>
          <Text type="secondary" style={{ fontSize: 12 }}>
            使用 DeepSeek 官方搜索接口；查询词上限 128 字符。
            <b>留空时自动复用</b>模型配置中指向官方 <code>api.deepseek.com</code> 的 Key。
          </Text>
          <Input.Password
            className="mt-1"
            value={deepseekKey}
            onChange={(e) => setDeepseekKey(e.target.value)}
            placeholder="留空 = 复用模型配置中的官方 DeepSeek Key"
            disabled={loading || saving}
            autoComplete="off"
          />
        </div>

        <div>
          <div style={{ fontSize: 14 }}>Tavily API Key</div>
          <Text type="secondary" style={{ fontSize: 12 }}>
            Tavily 支持结构化域名过滤；国内网络可能不稳定。
          </Text>
          <Input.Password
            className="mt-1"
            value={tavilyKey}
            onChange={(e) => setTavilyKey(e.target.value)}
            placeholder="tvly-...（留空表示不启用）"
            disabled={loading || saving}
            autoComplete="off"
          />
        </div>

        <div>
          <div style={{ fontSize: 14 }}>Brave Search API Key</div>
          <Text type="secondary" style={{ fontSize: 12 }}>
            域名过滤会转换为 `site:` / `-site:` 查询条件。
          </Text>
          <Input.Password
            className="mt-1"
            value={braveKey}
            onChange={(e) => setBraveKey(e.target.value)}
            placeholder="留空表示不启用 Brave"
            disabled={loading || saving}
            autoComplete="off"
          />
        </div>

        <Button
          type="primary"
          onClick={handleSave}
          loading={saving}
          disabled={loading}
        >
          保存
        </Button>
      </Space>
    </Card>
  );
}
