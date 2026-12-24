import { describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { MemoryRouter, Route, Routes } from 'react-router-dom';

// Станции двух «разных проектов» — раньше страница делила их на два списка.
const stations = [
  {
    id: 1,
    name: 'ws-1',
    displayName: 'space-1',
    state: 'ready',
    description: 'backend',
    isReady: true,
    handle: 'space-1',
  },
  {
    id: 2,
    name: 'ws-2',
    displayName: 'space-2',
    state: 'ready',
    description: '',
    isReady: true,
    handle: 'space-2',
  },
];

vi.mock('@/utils/mobx', () => ({
  useQuery: () => [{ items: stations, shadowLoad: vi.fn() }, Promise.resolve(true)],
}));
vi.mock('@/components/core/Page', () => ({
  Page: ({ children }: { children: React.ReactNode }) => <div>{children}</div>,
}));
vi.mock('@/services/me', () => ({ default: { is_admin: false } }));

import WorkstationsPage from './workstations';
import { press, renderLoaded } from '@/test/render';

describe('WorkstationsPage', () => {
  it('список станций один, а по клику открываются детали выбранного space', async () => {
    const { container } = await renderLoaded(
      <MemoryRouter initialEntries={['/spaces']}>
        <Routes>
          <Route path="spaces/:id?" element={<WorkstationsPage />} />
        </Routes>
      </MemoryRouter>,
    );
    // Заголовка над списком нет — список выглядит как ещё один сайдбар.
    expect(container.querySelector('h3')).toBeNull();
    expect(container.querySelector('[data-testid="station-1"]')).not.toBeNull();
    expect(container.querySelector('[data-testid="station-2"]')).not.toBeNull();
    expect(container.textContent).toContain('workstations.selectSpace');
    expect(container.textContent).not.toContain('onCurrentProject');

    await act(async () => {
      (container.querySelector('[data-testid="station-1"]') as HTMLButtonElement).click();
    });
    const details = container.querySelector('[data-testid="station-details-1"]');
    expect(details?.textContent).toContain('space-1');
    expect(details?.textContent).toContain('backend');
    expect(container.querySelector('a[href="/files?space=1"]')?.textContent).toBe(
      'workstations.files',
    );
    expect(container.querySelector('a[href="/spaces/1/changes"]')?.textContent).toBe(
      'workstations.changes',
    );

    // На телефоне список уступает место станции, «Назад» возвращает к нему.
    const column = container.querySelector('[data-testid="station-1"]')!.closest('[aria-label]')!.parentElement!;
    expect(column.className).toContain('hidden');
    await press(container, '← common.back');
    expect(column.className).not.toContain('hidden');
    expect(container.textContent).toContain('workstations.selectSpace');
  });

  it('ссылка на станцию открывает её сразу', async () => {
    const { container } = await renderLoaded(
      <MemoryRouter initialEntries={['/spaces/2']}>
        <Routes>
          <Route path="spaces/:id?" element={<WorkstationsPage />} />
        </Routes>
      </MemoryRouter>,
    );
    expect(container.querySelector('[data-testid="station-details-2"]')).not.toBeNull();
  });
});
