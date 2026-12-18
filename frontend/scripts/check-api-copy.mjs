#!/usr/bin/env node
/**
 * 契约副本一致性检查。
 *
 * 背景（README「接口契约副本」一节）：
 * 本目录下的 `API.md` 与 `openapi.json` 是后端契约的**逐字节副本**。
 * 副本最大的风险是**静默过期**：后端改了契约，前端还按旧副本写代码。
 * 因此 CI 里加一条：重新计算 `../backend/` 的 sha256，与副本不一致就失败。
 *
 * 用法：
 *   node scripts/check-api-copy.mjs            # 校验
 *   node scripts/check-api-copy.mjs --update   # 从后端重新复制（唯一允许的更新方式）
 *
 * 退出码：0 一致 / 1 不一致 / 2 后端副本目录不存在（此时跳过，不算失败）。
 */

import {createHash} from 'node:crypto';
import {copyFileSync, existsSync, readFileSync} from 'node:fs';
import {dirname, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const frontendDir = resolve(here, '..');
const backendDir = resolve(frontendDir, '../backend');

/**
 * 需要保持一致的副本文件。
 * 注意后端侧 API.md 在 `backend/docs/` 下，openapi.json 在 `backend/` 根下。
 */
const FILES = [
  {name: 'API.md', backend: 'docs/API.md'},
  {name: 'openapi.json', backend: 'openapi.json'},
];

const shouldUpdate = process.argv.includes('--update');

function sha256(file) {
  return createHash('sha256').update(readFileSync(file)).digest('hex');
}

function main() {
  const missing = FILES.filter(
    item => !existsSync(resolve(backendDir, item.backend)),
  ).map(item => item.backend);
  if (missing.length > 0) {
    console.warn(
      `[check:api-copy] 后端副本目录缺少 ${missing.join(', ')}，跳过检查。\n` +
        `  期望位置：${backendDir}`,
    );
    process.exit(2);
  }

  let failed = false;

  for (const item of FILES) {
    const name = item.name;
    const source = resolve(backendDir, item.backend);
    const copy = resolve(frontendDir, name);

    if (shouldUpdate) {
      copyFileSync(source, copy);
      console.log(`[check:api-copy] 已从后端更新 ${name}`);
      continue;
    }

    if (!existsSync(copy)) {
      console.error(`[check:api-copy] 缺少副本文件 ${name}`);
      failed = true;
      continue;
    }

    const sourceHash = sha256(source);
    const copyHash = sha256(copy);

    if (sourceHash === copyHash) {
      console.log(
        `[check:api-copy] ✓ ${name} 与后端一致 (${sourceHash.slice(0, 12)}…)`,
      );
    } else {
      console.error(
        `[check:api-copy] ✗ ${name} 与后端不一致\n` +
          `  后端：${sourceHash}\n` +
          `  副本：${copyHash}\n` +
          '  本目录的这两个文件禁止手工编辑；请运行 `pnpm check:api-copy --update` 重新复制。',
      );
      failed = true;
    }
  }

  process.exit(failed ? 1 : 0);
}

main();
