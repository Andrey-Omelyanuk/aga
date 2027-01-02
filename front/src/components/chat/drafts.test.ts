import { beforeEach, describe, expect, it, vi } from 'vitest';

const { me } = vi.hoisted(() => ({ me: { user: { id: 1 } } }));
vi.mock('@/services/me', () => ({ default: me }));

/** Вкладка, открытая заново: своё у неё — только то, что помнит браузер. */
async function openTab() {
  vi.resetModules();
  return (await import('./drafts')).drafts;
}

describe('черновики', () => {
  beforeEach(() => {
    localStorage.clear();
    me.user.id = 1;
  });

  it('переживает перезагрузку страницы, у каждого чата свой', async () => {
    (await openTab()).set(7, 'привет');
    const reloaded = await openTab();
    expect(reloaded.get(7)).toBe('привет');
    expect(reloaded.get(8)).toBe('');
  });

  it('отправленный не возвращается', async () => {
    const tab = await openTab();
    tab.set(7, 'привет');
    tab.set(7, '');
    expect((await openTab()).get(7)).toBe('');
  });

  it('текст соседней вкладки не подменяет тот, что в поле', async () => {
    const tab = await openTab();
    expect(tab.get(7)).toBe('');
    (await openTab()).set(7, 'из соседней');
    expect(tab.get(7)).toBe('');
  });

  it('за тем же компьютером другому человеку не виден', async () => {
    const tab = await openTab();
    tab.set(7, 'личное');
    me.user.id = 2;
    expect(tab.get(7)).toBe('');
  });
});
