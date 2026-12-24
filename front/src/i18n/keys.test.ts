/// <reference types="vite/client" />
import { describe, expect, it } from 'vitest';
import en from './locales/en.json';
import ru from './locales/ru.json';

// В unit-тестах `t` замокан как `key => key`, поэтому отсутствующий ключ в
// интерфейсе показывался бы самим ключом незаметно. Проверяем статически:
// каждая строка вида 'раздел.ключ' в исходниках — в `t('…')`, в `useAction` или
// в таблице подписей — есть в обоих языках.
const sources = import.meta.glob(['../**/*.{ts,tsx}', '!../**/*.test.{ts,tsx}'], {
  query: '?raw',
  import: 'default',
  eager: true,
}) as Record<string, string>;

function has(dict: unknown, key: string): boolean {
  let node: unknown = dict;
  for (const part of key.split('.')) {
    if (node === null || typeof node !== 'object' || !(part in node)) return false;
    node = (node as Record<string, unknown>)[part];
  }
  return typeof node === 'string';
}

function usedKeys(): Map<string, string> {
  const keys = new Map<string, string>();
  const re = new RegExp(`(['"])((?:${Object.keys(en).join('|')})\\.[A-Za-z0-9_.-]+)\\1`, 'g');
  for (const [file, code] of Object.entries(sources)) {
    for (const m of code.matchAll(re)) {
      keys.set(m[2], file);
    }
  }
  return keys;
}

describe('i18n keys', () => {
  it('finds translation keys in sources', () => {
    expect(usedKeys().size).toBeGreaterThan(100);
  });

  it('every key exists in en and ru', () => {
    const missing = [...usedKeys()]
      .flatMap(([key, file]) => [
        // Ключ с числом (`t(key, { count })`) живёт формами: key_one, key_other….
        ...(has(en, key) || has(en, `${key}_other`) ? [] : [`en: ${key} (${file})`]),
        ...(has(ru, key) || has(ru, `${key}_other`) ? [] : [`ru: ${key} (${file})`]),
      ]);
    expect(missing).toEqual([]);
  });
});
