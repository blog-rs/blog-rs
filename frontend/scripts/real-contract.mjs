// Validate real successful responses against the same schema used by TypeScript.
// Only report paths and schema errors. Session and profile data stay in memory.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import Ajv2020 from 'ajv/dist/2020.js';

const spec = JSON.parse(
  readFileSync(new URL('../../backend/openapi.json', import.meta.url), 'utf8'),
);
const ajv = new Ajv2020({strict: false, validateFormats: false});

export async function checked(response, path, method = 'get', status = 200) {
  const op = method.toUpperCase() + ' ' + path;
  assert.equal(response.status(), status, op);
  const schema =
    spec.paths['/api/v1' + path][method].responses[status].content[
      'application/json'
    ].schema;
  const validate = ajv.compile({components: spec.components, ...schema});
  const body = await Promise.race([
    response.json(),
    new Promise((_, reject) => {
      setTimeout(
        () => reject(new Error('Timed out reading ' + op)),
        10000,
      ).unref();
    }),
  ]);
  assert.ok(validate(body), op + ' ' + ajv.errorsText(validate.errors));
  return body;
}

export async function publicContract(request) {
  for (const [path, real = path] of [
    ['/settings'],
    ['/articles/{key}', '/articles/issue-1'],
    ['/articles/{key}/comments', '/articles/issue-1/comments'],
    ['/pages'],
    ['/pages/{slug}', '/pages/info'],
    ['/categories'],
    ['/categories/{key}', '/categories/notes'],
  ]) {
    await checked(await request.get('/api/v1' + real), path);
  }
  const list = '/api/v1/articles?status=published&page_size=100';
  const first = await checked(await request.get(list), '/articles');
  assert.equal(first.data.length, 100);
  assert.equal(first.meta.has_more, true);
  assert.ok(first.meta.next_cursor);
  const last = await checked(
    await request.get(
      list + '&cursor=' + encodeURIComponent(first.meta.next_cursor),
    ),
    '/articles',
  );
  assert.equal(last.data.length, 25);
  assert.equal(last.meta.has_more, false);
  assert.equal(last.meta.next_cursor, null);
  assert.equal(
    new Set([...first.data, ...last.data].map(post => post.id)).size,
    125,
  );
  assert.ok(first.data.every(post => !('content_md' in post)));
}

export async function adminContract(request) {
  for (const path of [
    '/users/me',
    '/users',
    '/settings',
    '/users/me/bookmarks',
    '/media',
    '/comments',
    '/alerts',
    '/audit-logs',
  ]) {
    await checked(await request.get('/api/v1' + path), path);
  }
}
