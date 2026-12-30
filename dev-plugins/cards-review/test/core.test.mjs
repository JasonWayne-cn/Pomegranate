import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import vm from "node:vm";

const code = fs.readFileSync(new URL("../main.js", import.meta.url), "utf8");
const module = { exports: {} };
vm.runInNewContext(code, {
  module,
  exports: module.exports,
  console,
  setTimeout,
  clearTimeout,
  Date,
  Math,
  JSON,
  Promise,
  HTMLElement: class {},
  HTMLInputElement: class {},
  HTMLTextAreaElement: class {},
  HTMLSelectElement: class {},
});

const core = module.exports.__test;

test("内联 ts-fsrs 可用", () => {
  assert.equal(core.hasFsrs(), true);
});

test("escapeHtml 转义特殊字符", () => {
  assert.equal(core.escapeHtml('<b>&"'), "&lt;b&gt;&amp;&quot;");
  assert.equal(core.escapeHtml(null), "");
});

test("toSqliteLocal 输出本地时间格式", () => {
  const d = new Date(2026, 11, 30, 9, 5, 3);
  assert.equal(core.toSqliteLocal(d), "2026-12-30 09:05:03");
});

test("formatNextInterval 覆盖分钟/小时/天", () => {
  const now = new Date(2026, 0, 1, 12, 0, 0);
  assert.equal(core.formatNextInterval({ due: new Date(now.getTime() + 30_000) }, now), "<1分钟");
  assert.equal(core.formatNextInterval({ due: new Date(now.getTime() + 30 * 60_000) }, now), "30分钟");
  assert.equal(core.formatNextInterval({ due: new Date(now.getTime() + 5 * 3600_000) }, now), "5小时");
  assert.equal(core.formatNextInterval({ due: new Date(now.getTime() + 3 * 86400_000) }, now), "3天");
});
