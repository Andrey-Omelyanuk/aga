import { beforeEach, describe, expect, it, vi } from 'vitest';

const { http } = vi.hoisted(() => ({ http: { put: vi.fn() } }));
vi.mock('./http', () => ({ default: http }));

/** Настройки только что открытой страницы: вход ещё не выполнен. */
async function freshPage() {
  vi.resetModules();
  return (await import('./preferences')).default;
}

describe('настройки человека', () => {
  beforeEach(() => http.put.mockClear());

  it('новое значение уходит в ядро, прежнее повторно — нет', async () => {
    const preferences = await freshPage();
    preferences.load({ project: 1 });
    preferences.set('project', 1);
    expect(http.put).not.toHaveBeenCalled();
    preferences.set('project', 2);
    expect(http.put.mock.calls).toEqual([['/users/me/preferences/project', { value: 2 }]]);
  });

  it('выбранное до входа сохраняется после него и сильнее прежнего', async () => {
    const preferences = await freshPage();
    preferences.set('lang', 'en');
    expect(http.put).not.toHaveBeenCalled();
    preferences.load({ lang: 'ru', project: 1 });
    expect(preferences.get('lang')).toBe('en');
    expect(preferences.get('project')).toBe(1);
    expect(http.put.mock.calls).toEqual([['/users/me/preferences/lang', { value: 'en' }]]);
  });

  it('следующему вошедшему настройки прежнего не достаются', async () => {
    const preferences = await freshPage();
    preferences.load({ lang: 'en' });
    preferences.load({});
    expect(preferences.get('lang')).toBeUndefined();
    expect(http.put).not.toHaveBeenCalled();
  });
});
