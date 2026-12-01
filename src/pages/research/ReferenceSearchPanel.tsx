import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Alert,
  Button,
  Card,
  Empty,
  Input,
  List,
  Modal,
  Pagination,
  Select,
  Space,
  Tag,
  Typography,
  message,
} from "antd";
import { ExternalLink, FileUp, Plus, Search } from "lucide-react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { researchSearchApi } from "@/lib/api/researchSearch";
import type {
  CitationImportOutcome,
  ReferenceItem,
  ReferenceSourceInfo,
} from "@/types/researchSearch";

const { Text, Paragraph } = Typography;

interface Props {
  projectId: number;
  /** 文献库发生变化（新增 / 导入）后刷新 */
  onImported: () => void;
}

const PAGE_SIZE = 20;

export function ReferenceSearchPanel({ projectId, onImported }: Props) {
  const [sources, setSources] = useState<ReferenceSourceInfo[]>([]);
  const [source, setSource] = useState("openalex");
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(1);
  const [items, setItems] = useState<ReferenceItem[]>([]);
  const [total, setTotal] = useState<number | null>(null);
  const [cached, setCached] = useState(false);
  const [loading, setLoading] = useState(false);
  const [searched, setSearched] = useState(false);
  const [addingKey, setAddingKey] = useState<string | null>(null);

  const [pasteOpen, setPasteOpen] = useState(false);
  const [pasteText, setPasteText] = useState("");
  const [importing, setImporting] = useState(false);
  const [outcome, setOutcome] = useState<CitationImportOutcome | null>(null);

  useEffect(() => {
    researchSearchApi
      .sources()
      .then(setSources)
      .catch((err) => message.error(`加载检索来源失败：${String(err)}`));
  }, []);

  const searchableSources = useMemo(
    () => sources.filter((item) => item.searchable),
    [sources],
  );
  const jumpSources = useMemo(
    () => sources.filter((item) => item.importable && !item.searchable),
    [sources],
  );
  const currentSource = useMemo(
    () => sources.find((item) => item.id === source) ?? null,
    [sources, source],
  );

  const runSearch = useCallback(
    async (targetPage = 1) => {
      const keyword = query.trim();
      if (!keyword) {
        message.info("请输入检索关键词");
        return;
      }
      setLoading(true);
      try {
        const result = await researchSearchApi.search(
          source,
          keyword,
          targetPage,
          PAGE_SIZE,
        );
        setItems(result.items);
        setTotal(result.total);
        setCached(result.cached);
        setPage(result.page);
        setSearched(true);
        if (result.items.length === 0) {
          message.info("没有找到匹配的文献，换个关键词试试");
        }
      } catch (err) {
        message.error(String(err));
      } finally {
        setLoading(false);
      }
    },
    [query, source],
  );

  async function handleAdd(item: ReferenceItem) {
    const key = `${item.source}:${item.externalId}`;
    setAddingKey(key);
    try {
      const result = await researchSearchApi.addReference(projectId, item);
      if (result.created) {
        message.success("已加入文献库");
      } else {
        message.info("文献库中已存在，未重复添加");
      }
      onImported();
    } catch (err) {
      message.error(String(err));
    } finally {
      setAddingKey(null);
    }
  }

  async function handleOpenScholar(sourceId: string) {
    const keyword = query.trim();
    if (!keyword) {
      message.info("请先输入检索关键词");
      return;
    }
    try {
      const url = await researchSearchApi.buildScholarUrl(sourceId, keyword);
      await openUrl(url);
    } catch (err) {
      message.error(String(err));
    }
  }

  function applyOutcome(result: CitationImportOutcome) {
    setOutcome(result);
    if (result.imported > 0) {
      onImported();
    }
    message.success(
      `导入完成：新增 ${result.imported}，跳过 ${result.skipped}，失败 ${result.failed}`,
    );
  }

  async function handleImportText() {
    if (!pasteText.trim()) {
      message.info("请先粘贴题录内容");
      return;
    }
    setImporting(true);
    try {
      const result = await researchSearchApi.importText(projectId, pasteText);
      setPasteOpen(false);
      setPasteText("");
      applyOutcome(result);
    } catch (err) {
      message.error(String(err));
    } finally {
      setImporting(false);
    }
  }

  async function handleImportFile() {
    let selected: string | string[] | null;
    try {
      selected = await openDialog({
        multiple: false,
        filters: [
          {
            name: "题录文件",
            extensions: ["ris", "txt", "bib", "xml", "nbib", "enw"],
          },
        ],
      });
    } catch (err) {
      message.error(String(err));
      return;
    }
    if (typeof selected !== "string") {
      return;
    }
    setImporting(true);
    try {
      const result = await researchSearchApi.importFile(projectId, selected);
      applyOutcome(result);
    } catch (err) {
      message.error(String(err));
    } finally {
      setImporting(false);
    }
  }

  const showPagination = total != null && total > PAGE_SIZE;

  return (
    <div className="space-y-4">
      <Card
        title={
          <Space size={6}>
            <Search size={16} />
            在线检索
          </Space>
        }
        extra={
          cached ? <Tag color="green">缓存命中</Tag> : undefined
        }
      >
        <Space.Compact style={{ width: "100%" }}>
          <Select
            value={source}
            onChange={(value) => {
              setSource(value);
              setItems([]);
              setTotal(null);
              setSearched(false);
            }}
            style={{ width: 190 }}
            options={searchableSources.map((item) => ({
              value: item.id,
              label: item.name,
            }))}
          />
          <Input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onPressEnter={() => void runSearch(1)}
            placeholder="标题 / 作者 / 关键词"
            allowClear
          />
          <Button
            type="primary"
            loading={loading}
            onClick={() => void runSearch(1)}
          >
            检索
          </Button>
        </Space.Compact>
        {currentSource ? (
          <Text type="secondary" className="mt-2 block text-xs">
            {currentSource.note}
          </Text>
        ) : null}

        <div className="mt-4">
          {items.length === 0 ? (
            <Empty
              image={Empty.PRESENTED_IMAGE_SIMPLE}
              description={
                searched ? "没有检索结果" : "输入关键词，从开放学术数据库检索文献"
              }
            />
          ) : (
            <List
              dataSource={items}
              rowKey={(item) => `${item.source}:${item.externalId}`}
              loading={loading}
              renderItem={(item) => (
                <List.Item
                  actions={[
                    <Button
                      key="add"
                      size="small"
                      icon={<Plus size={13} />}
                      loading={
                        addingKey === `${item.source}:${item.externalId}`
                      }
                      onClick={() => void handleAdd(item)}
                    >
                      加入文献库
                    </Button>,
                  ]}
                >
                  <List.Item.Meta
                    title={
                      <div className="space-x-1">
                        <span>{item.title}</span>
                        {item.doi ? (
                          <Tag color="blue" className="!ml-1">
                            DOI
                          </Tag>
                        ) : null}
                        {item.openAccessUrl ? (
                          <Tag color="green" className="!ml-1">
                            开放获取
                          </Tag>
                        ) : null}
                      </div>
                    }
                    description={
                      <div className="space-y-1">
                        <Text type="secondary" className="text-xs">
                          {[
                            item.authors || "作者未知",
                            item.venue,
                            item.year ? String(item.year) : "",
                            item.citedBy != null
                              ? `被引 ${item.citedBy}`
                              : "",
                          ]
                            .filter(Boolean)
                            .join(" · ")}
                        </Text>
                        {item.abstractText ? (
                          <Paragraph
                            type="secondary"
                            className="!mb-0 text-xs"
                            ellipsis={{ rows: 2, expandable: true, symbol: "展开" }}
                          >
                            {item.abstractText}
                          </Paragraph>
                        ) : null}
                      </div>
                    }
                  />
                </List.Item>
              )}
            />
          )}
        </div>

        {showPagination ? (
          <div className="mt-3 flex justify-end">
            <Pagination
              current={page}
              pageSize={PAGE_SIZE}
              total={Math.min(total ?? 0, 10_000)}
              showSizeChanger={false}
              onChange={(next) => void runSearch(next)}
            />
          </div>
        ) : null}
      </Card>

      <Card
        title={
          <Space size={6}>
            <FileUp size={16} />
            中文平台（浏览器检索 + 题录导入）
          </Space>
        }
      >
        <Alert
          type="info"
          showIcon
          className="!mb-3"
          message="应用不抓取知网 / 百度学术。请在浏览器中使用自己的账号检索，导出题录文件或复制题录后带回导入。"
        />
        <Space wrap>
          {jumpSources.map((item) => (
            <Button
              key={item.id}
              icon={<ExternalLink size={14} />}
              onClick={() => void handleOpenScholar(item.id)}
            >
              在{item.name}检索
            </Button>
          ))}
          <Button
            icon={<FileUp size={14} />}
            loading={importing}
            onClick={() => void handleImportFile()}
          >
            导入题录文件
          </Button>
          <Button onClick={() => setPasteOpen(true)}>粘贴题录</Button>
        </Space>
        <Text type="secondary" className="mt-3 block text-xs">
          支持 RIS、EndNote（含 XML）、RefWorks、BibTeX；知网请导出 EndNote /
          RefWorks，百度学术可用 EndNote / BibTeX。
        </Text>
      </Card>

      <Modal
        title="粘贴题录"
        open={pasteOpen}
        onCancel={() => setPasteOpen(false)}
        onOk={() => void handleImportText()}
        confirmLoading={importing}
        okText="导入"
        width={640}
        destroyOnClose
      >
        <Input.TextArea
          rows={10}
          value={pasteText}
          onChange={(e) => setPasteText(e.target.value)}
          placeholder="粘贴从知网 / 百度学术导出的题录文本（RIS / EndNote / RefWorks / BibTeX）"
        />
      </Modal>

      <Modal
        title="导入结果"
        open={outcome != null}
        onCancel={() => setOutcome(null)}
        footer={<Button onClick={() => setOutcome(null)}>关闭</Button>}
        width={720}
      >
        {outcome ? (
          <div className="space-y-3">
            <Space wrap>
              <Tag color="green">格式：{outcome.format}</Tag>
              <Tag color="blue">新增 {outcome.imported}</Tag>
              <Tag>跳过 {outcome.skipped}</Tag>
              <Tag color={outcome.failed > 0 ? "red" : "default"}>
                失败 {outcome.failed}
              </Tag>
            </Space>
            <List
              size="small"
              dataSource={outcome.items}
              rowKey={(item) => `${item.title}-${item.status}-${item.message}`}
              renderItem={(item) => (
                <List.Item>
                  <div className="flex w-full items-center justify-between gap-2">
                    <span className="min-w-0 truncate text-sm" title={item.title}>
                      {item.title}
                    </span>
                    <Space size={6} className="shrink-0">
                      <Tag
                        color={
                          item.status === "imported"
                            ? "green"
                            : item.status === "skipped"
                              ? "gold"
                              : "red"
                        }
                      >
                        {item.status === "imported"
                          ? "已导入"
                          : item.status === "skipped"
                            ? "跳过"
                            : "失败"}
                      </Tag>
                      <Text type="secondary" className="text-xs">
                        {item.message}
                      </Text>
                    </Space>
                  </div>
                </List.Item>
              )}
            />
          </div>
        ) : null}
      </Modal>
    </div>
  );
}
