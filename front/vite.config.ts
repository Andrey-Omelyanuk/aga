import { defineConfig } from 'vitest/config';
import react from '@vitejs/plugin-react';
import path from 'node:path';

export default defineConfig({
  // make front-dev: у vite каждого стенда свой кеш, чтобы они не перезаписывали
  // друг другу зависимости. Не задан — кеш по умолчанию.
  cacheDir: process.env.AGA_VITE_CACHE,
  plugins: [react()],
  // mobx-model-ui различает модели по имени класса. Минификация сжала бы имена
  // разных классов до одной буквы — собранный фронт падал бы на старте с белым
  // экраном («Id field already registered in model "i"»).
  esbuild: { keepNames: true },
  resolve: {
    alias: {
      '@': path.resolve(__dirname, './src'),
    },
  },
  server: {
    port: 8081,
  },
  test: {
    environment: 'jsdom',
    globals: true,
    setupFiles: ['./src/test/setup.ts'],
  },
});