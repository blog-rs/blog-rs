// @ts-check
/**
 * ESLint 9+ flat config。
 *
 * 为什么是 ESLint 而不是 Biome（二选一，设计文档 §2 要求说明理由）：
 * - `.astro` 与 `.vue` 两种单文件组件都要能 lint，`eslint-plugin-astro` +
 *   `eslint-plugin-vue` 是这两个生态里维护最活跃的方案；
 * - `typescript-eslint` 与 `tsc`（astro check）共用同一套 TS 版本（5.9.3），
 *   不会出现「编辑器过但 CI 挂」的两套类型系统。
 *
 * 注意：TypeScript 5.9.3 是**刻意选择**，不是疏忽 —— TS 7 是原生编译器，
 * 其 npm 包不再提供 JS 编译器 API，现阶段会直接让 typescript-eslint 与
 * `astro check` 无法工作（详见 README 的「与设计文档的偏离」）。
 */
import js from '@eslint/js';
import {defineConfig} from 'eslint/config';
import eslintConfigPrettier from 'eslint-config-prettier';
import eslintPluginAstro from 'eslint-plugin-astro';
import eslintPluginVue from 'eslint-plugin-vue';
import globals from 'globals';
import tseslint from 'typescript-eslint';
import vueParser from 'vue-eslint-parser';

export default defineConfig(
  {
    ignores: [
      'dist/**',
      'gateway/**',
      '.astro/**',
      'node_modules/**',
      '.pnpm-store/**',
      '.pnpm-cache/**',
      '.pnpm-state/**',
      'coverage/**',
      'playwright-report/**',
      'test-results/**',
      'src/lib/api/schema.gen.ts',
      'fixtures/**',
    ],
  },

  js.configs.recommended,
  ...tseslint.configs.recommended,

  // ---- .astro ----
  ...eslintPluginAstro.configs.recommended,
  {
    files: ['**/*.astro'],
    languageOptions: {
      parserOptions: {
        parser: tseslint.parser,
        extraFileExtensions: ['.astro'],
      },
    },
  },

  // ---- .vue ----
  ...eslintPluginVue.configs['flat/recommended'],
  {
    files: ['**/*.vue'],
    languageOptions: {
      parser: vueParser,
      parserOptions: {
        parser: tseslint.parser,
        ecmaVersion: 'latest',
        sourceType: 'module',
        extraFileExtensions: ['.vue'],
      },
    },
    rules: {
      // 组件名用多词，避免与 HTML 元素冲突；但后台视图用 XxxView 已满足。
      'vue/multi-word-component-names': 'off',
      // 模板里的属性换行由 Prettier 决定。
      'vue/max-attributes-per-line': 'off',
      'vue/singleline-html-element-content-newline': 'off',
      'vue/html-self-closing': 'off',
    },
  },

  // ---- 全局 ----
  {
    languageOptions: {
      ecmaVersion: 'latest',
      sourceType: 'module',
      globals: {
        ...globals.browser,
        ...globals.node,
      },
    },
    rules: {
      // 注释里允许出现中文等非 ASCII（本工程注释统一中文）。
      'no-irregular-whitespace': [
        'error',
        {skipComments: true, skipStrings: true},
      ],
      'no-console': ['warn', {allow: ['warn', 'error', 'info']}],
      eqeqeq: ['error', 'always', {null: 'ignore'}],
      'prefer-const': 'error',
      '@typescript-eslint/no-unused-vars': [
        'error',
        {
          argsIgnorePattern: '^_',
          varsIgnorePattern: '^_',
          caughtErrors: 'none',
        },
      ],
      '@typescript-eslint/consistent-type-imports': [
        'error',
        {prefer: 'type-imports'},
      ],
      '@typescript-eslint/no-explicit-any': 'error',
    },
  },

  // ---- 脚本与测试 ----
  {
    files: ['scripts/**/*.mjs', 'e2e/**/*.ts', 'tests/**/*.ts'],
    rules: {
      'no-console': 'off',
    },
  },

  // Prettier 负责布局，以下 Google TS/JS 规则补充语法和控制流约束。
  eslintConfigPrettier,
  {
    rules: {
      'sort-imports': ['error', {ignoreDeclarationSort: true}],
      'no-duplicate-imports': ['error', {allowSeparateTypeImports: true}],
      '@typescript-eslint/array-type': ['error', {default: 'array-simple'}],
      curly: ['error', 'all'],
      'no-var': 'error',
      'one-var': ['error', 'never'],
      'no-array-constructor': 'error',
      'no-object-constructor': 'error',
      'no-new-wrappers': 'error',
      'no-multi-str': 'error',
      'no-eval': 'error',
      'no-implied-eval': 'error',
      'no-throw-literal': 'error',
      'no-sequences': 'error',
      'no-labels': 'error',
      'no-extend-native': 'error',
      'guard-for-in': 'error',
      'object-shorthand': ['error', 'always'],
      'prefer-rest-params': 'error',
      'prefer-spread': 'error',
      'prefer-arrow-callback': 'error',
      'new-cap': ['error', {capIsNew: false}],
      radix: 'error',
      '@typescript-eslint/consistent-type-assertions': [
        'error',
        {assertionStyle: 'as'},
      ],
      '@typescript-eslint/no-inferrable-types': 'error',
      '@typescript-eslint/no-non-null-asserted-optional-chain': 'error',
      '@typescript-eslint/no-unsafe-function-type': 'error',
      '@typescript-eslint/no-wrapper-object-types': 'error',
    },
  },
  {
    files: [
      'src/**/*.{ts,tsx,js,mjs,cjs,jsx,vue,astro}',
      'public/**/*.{js,mjs,cjs}',
    ],
    rules: {
      complexity: ['error', 10],
      'max-lines': [
        'error',
        {max: 500, skipBlankLines: false, skipComments: false},
      ],
    },
  },
);
