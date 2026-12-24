import { beforeEach, expect, it, vi } from 'vitest';

/** Язык при открытии страницы: настройка i18n выполняется заново. */
async function languageOnLoad() {
  vi.resetModules();
  return (await import('./config')).default.language;
}

beforeEach(() => localStorage.clear());

it('без выбора язык — русский', async () => {
  expect(await languageOnLoad()).toBe('ru');
});

it('выбранный язык сохраняется и действует после перезагрузки страницы', async () => {
  (await import('./config')).changeLanguage('en');
  expect(localStorage.getItem('aga_lang')).toBe('en');
  expect(await languageOnLoad()).toBe('en');
});
