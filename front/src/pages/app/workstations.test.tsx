import { describe, expect, it, vi } from 'vitest';
import { act } from 'react';
import { MemoryRouter } from 'react-router-dom';
import { createRoot } from 'react-dom/client';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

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

describe('WorkstationsPage', () => {
  it('список станций один, а по клику открываются детали выбранного space', async () => {
    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);
    await act(async () => {
      root.render(
        <MemoryRouter>
          <WorkstationsPage />
        </MemoryRouter>,
      );
    });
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
    act(() => root.unmount());
  });
});
