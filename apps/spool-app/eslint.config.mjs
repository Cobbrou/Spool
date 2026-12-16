import { plugin as shadcn } from '@shadcn/lint';
import tsParser from '@typescript-eslint/parser';
import { defineConfig } from 'eslint/config';
import svelteParser from 'svelte-eslint-parser';

const sharedShadcnRules = {
  'shadcn/no-raw-colors': 'error',
  'shadcn/no-arbitrary-values': 'error',
  'shadcn/no-unknown-classes': 'error',
  'shadcn/require-static-classes': 'error',
};

export default defineConfig([
  {
    ignores: ['dist/**', 'src-tauri/**', 'node_modules/**'],
  },
  {
    files: ['src/**/*.svelte'],
    languageOptions: {
      parser: svelteParser,
      parserOptions: {
        parser: tsParser,
      },
    },
    plugins: { shadcn },
    settings: {
      shadcn: {
        css: './src/styles/theme.css',
      },
    },
    rules: {
      ...sharedShadcnRules,
      'shadcn/no-restyle': ['error', { allow: ['layout'] }],
    },
  },
  {
    files: ['src/components/ui/**/*.svelte'],
    rules: {
      'shadcn/no-restyle': 'off',
    },
  },
  {
    files: ['src/**/*.ts'],
    languageOptions: {
      parser: tsParser,
    },
    plugins: { shadcn },
    settings: {
      shadcn: {
        css: './src/styles/theme.css',
      },
    },
    rules: {
      ...sharedShadcnRules,
    },
  },
]);
